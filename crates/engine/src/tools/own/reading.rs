//! The tools over Sepia's own records: opening, listing, searching and following them, and their numbers.

use super::*;
use crate::tools::own_cel::{self, Ev};
use std::collections::{BTreeMap, BTreeSet};

/// Numbers cut into ranges with round edges, as a model's spread does.
fn ranges(numbers: &[f64], whole: bool) -> Vec<Value> {
    let (Some(low), Some(high)) = (numbers.iter().cloned().reduce(f64::min), numbers.iter().cloned().reduce(f64::max)) else { return Vec::new() };
    let mut distinct: Vec<f64> = numbers.to_vec();
    distinct.sort_by(f64::total_cmp);
    distinct.dedup();
    let edges: Vec<f64> = if whole && distinct.len() <= 6 && high - low < 24.0 {
        let mut edges = distinct.clone();
        edges.push(high + 1.0);
        edges
    } else if low == high {
        vec![low, low + 1.0]
    } else {
        let step = explore::round_step(low, high, whole);
        let start = (low / step).floor() * step;
        let n = ((high - start) / step).floor() as usize + 1;
        (0..=n).map(|i| start + step * i as f64).collect()
    };
    let shown = |n: f64| if whole { json!(n as i64) } else { json!(n) };
    edges
        .windows(2)
        .filter_map(|w| {
            let count = numbers.iter().filter(|n| **n >= w[0] && **n < w[1]).count();
            (count > 0).then(|| json!({ "from": shown(w[0]), "to": shown(w[1]), "count": count }))
        })
        .collect()
}

impl Engine<'_> {
    /// One record by its id, if the reader may see it. One they can't looks the same as one that isn't there.
    fn own_one(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, id: &str) -> Result<Own, Refusal> {
        // One decision is read alone, unless this call has read them all already.
        if t.name == "Decision" && !owns.rows.contains_key("Decision") {
            let run: i64 = id.parse().map_err(|_| Refusal::not_found())?;
            return self.decisions_of(call, owns, Runs::Ids(&[run]))?.pop().ok_or_else(Refusal::not_found);
        }
        if t.name == "Document" {
            let mut found = [self.one_document(call, id)?];
            in_iso(t.name, &mut found);
            let [found] = found;
            return Ok(found);
        }
        self.own_rows(call, owns, t.name)?;
        Self::rows_of(owns, t.name).iter().find(|o| o.id == id).cloned().ok_or_else(Refusal::not_found)
    }

    /// The title of any record, of a model's type or one of Sepia's own, as the reader may read it.
    fn any_title(&mut self, call: &mut Call<'_>, owns: &mut Owns, object: &str) -> Result<Option<Value>, Refusal> {
        let Some((ty, id)) = object.split_once('/') else { return Ok(None) };
        if let Some(t) = own_type(ty) {
            if !self.may_read_own(call.actor, t) {
                return Ok(None);
            }
            return Ok(self.own_one(call, owns, t, id).ok().map(|o| o.title));
        }
        match self.visible(call, object) {
            Ok((ty, id)) => {
                let ty = ty.to_string();
                Ok(Some(self.title_of(call, &ty, &id)?))
            }
            Err(_) => Ok(None),
        }
    }

    /// A tool call about one of Sepia's own types, if it is one. Everything else goes on to the model's tools.
    pub(crate) fn own_tool(&mut self, call: &mut Call<'_>, tool: &str, args: &Value) -> Option<Result<Value, Refusal>> {
        let named = |key: &str| optional_string(args, key).map(|s| s.split(['/', '.']).next().unwrap_or(s).to_string());
        let ty = match tool {
            "read" | "open" | "linked" | "compute" | "history" | "neighbourhood" | "prepare_action" | "run_action" | "flag" => named("object"),
            "query" | "spread" | "totals" | "search" | "flags" | "agent_candidates" => named("type"),
            "metric" => named("name"),
            "path" => named("from"),
            _ => None,
        }?;
        let t = own_type(&ty)?;
        let mut owns = Owns::default();
        Some(self.readable_own(call, t.name).and_then(|t| match tool {
            // Sepia's own things aren't kept in the history, so they can only be read as they are now.
            "read" if args.get("as_of").is_some_and(|a| !a.is_null()) => Err(Refusal::new(
                "no_past",
                format!("A {} is one of Sepia's own things, which can only be read as it is now.", t.name),
                "Leave `as_of` out.",
            )),
            "read" | "open" => self.own_read(call, &mut owns, t, args),
            "query" => self.own_query(call, &mut owns, t, args),
            "metric" => self.own_metric(call, &mut owns, t, args),
            "spread" => self.own_spread(call, &mut owns, t, args),
            "search" => self.own_search(call, &mut owns, t, args),
            "linked" => self.own_linked(call, &mut owns, t, args),
            "compute" => self.own_compute(call, &mut owns, t, args),
            "neighbourhood" if t.name == "Document" => self.document_around(call, &mut owns, t, args),
            "prepare_action" | "run_action" | "flag" => Err(Refusal::new(
                "sepias_own",
                format!("A {} is one of Sepia's own things, so it has no actions in the model, and nothing raises a signal on it.", t.name),
                "Decide a waiting decision with `decide`, and act on the record it's about instead.",
            )),
            _ => Err(Refusal::new(
                "sepias_own",
                format!("A {} is one of Sepia's own things, so this tool doesn't read it.", t.name),
                "Read one with `read`, list them with `query`, and count them with `metric`.",
            )),
        }))
    }

    /// Sepia's own types the reader may read, as the catalog lists a model's types, marked `builtin`.
    pub(crate) fn own_catalog(&self, call: &Call<'_>) -> Vec<Value> {
        let mut types: Vec<Value> = OWN_TYPES.iter().filter(|t| self.may_read_own(call.actor, t)).map(|t| own_described(t, true)).collect();
        // A model that names no kinds of document has none to show.
        if self.compiled.ontology.documents.is_empty() {
            for t in types.iter_mut().filter(|t| t["name"] == "Document") {
                for list in ["members", "key_properties"] {
                    if let Some(list) = t[list].as_array_mut() {
                        list.retain(|m| m != "kind" && m["name"] != "kind");
                    }
                }
            }
        }
        types
    }

    /// Sepia's own types and their members that match what was asked, for `search_model`.
    pub(crate) fn own_model_search(&self, call: &Call<'_>, words: &[String]) -> Vec<(usize, Value)> {
        let mut found = Vec::new();
        for t in OWN_TYPES.iter().filter(|t| self.may_read_own(call.actor, t)) {
            let named = tokens(t.name);
            let called = tokens(&t.aliases.join(" "));
            let meaning = tokens(t.meaning);
            let score: usize = words.iter().map(|w| 3 * usize::from(named.contains(w)) + 3 * usize::from(called.contains(w)) + usize::from(meaning.contains(w))).sum();
            if score > 0 {
                found.push((score + if named.as_slice() == words { 10 } else { 0 }, own_described(t, false)));
            }
            for (name, kind, meaning) in t.props.iter().map(|p| (p.name, p.ty, p.meaning)).chain(t.measures.iter().map(|m| (m.name, m.returns, m.meaning))) {
                let (n, m) = (tokens(name), tokens(meaning));
                let score: usize = words.iter().map(|w| 3 * usize::from(n.contains(w)) + usize::from(m.contains(w))).sum();
                if score > 1 {
                    found.push((score, json!({ "kind": "property", "name": format!("{}.{name}", t.name), "type": kind, "meaning": meaning, "builtin": true })));
                }
            }
        }
        found
    }

    pub(crate) fn own_type_names(&self, call: &Call<'_>) -> Vec<&'static str> {
        OWN_TYPES.iter().filter(|t| self.may_read_own(call.actor, t)).map(|t| t.name).collect()
    }

    /// Titles for any of these that are Sepia's own, as the reader may see them.
    pub(crate) fn own_titles(&mut self, call: &mut Call<'_>, objects: &[String], out: &mut Map<String, Value>) -> Result<(), Refusal> {
        let mut owns = Owns::default();
        for object in objects {
            let Some((ty, _)) = object.split_once('/') else { continue };
            if own_type(ty).is_none() {
                continue;
            }
            if let Some(title) = self.any_title(call, &mut owns, object)? {
                call.records.push(object.clone());
                out.insert(object.clone(), title);
            }
        }
        Ok(())
    }

    /// The semantic object of one of Sepia's own things, in the same seven parts as any record.
    fn own_read(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let given = string_arg(args, "object")?;
        let (_, id) = given.split_once('/').ok_or_else(|| Refusal::new("bad_object", format!("`{given}` isn't a record."), "Write a record as Type/id."))?;
        let own = self.own_one(call, owns, t, id)?;
        let object = format!("{}/{}", t.name, own.id);
        let wanted = object::wanted_parts(args)?;
        let first = args.get("first").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(FIRST_PER_LINK).min(MOST_PER_LINK);
        call.records.push(object.clone());
        let part = |p: &str| object::part_id(&object, p);
        let item = |p: &str, i: &str| format!("{object}#{p}.{i}");
        let mut out = json!({ "object": object, "model_version": self.compiled.version });
        let mut keys = Map::new();
        for k in t.key {
            if let Some(v) = own.values.get(*k).or_else(|| own.measures.get(*k)) {
                keys.insert(k.to_string(), v.clone());
            }
        }
        out["identity"] = json!({
            "part": part("identity"),
            "object": object,
            "type": t.name,
            "meaning": t.meaning,
            "title": own.title,
            "key_values": keys,
            "state": { "source_missing": false, "quarantined": false },
            "builtin": true,
        });
        for p in &wanted {
            let value = match p.as_str() {
                "values" => {
                    let values: Vec<Value> = t
                        .props
                        .iter()
                        .map(|p| {
                            let mut v = json!({ "part": item("values", p.name), "name": p.name, "type": p.ty, "meaning": p.meaning, "value": own.values.get(p.name).cloned().unwrap_or(Value::Null), "source": { "system": "sepia", "table": t.table, "row": own.id } });
                            if p.written {
                                v["written"] = json!(true);
                            }
                            v
                        })
                        .collect();
                    json!({ "part": part("values"), "values": values })
                }
                "links" => {
                    let mut links = Vec::new();
                    for l in t.links {
                        let targets = own.links.get(l.name).cloned().unwrap_or_default();
                        // A decision that makes a record is about no record yet, so it has no link to one.
                        if l.to.is_none() && targets.is_empty() {
                            continue;
                        }
                        let mut shown = Vec::new();
                        for target in targets.iter().take(first) {
                            let title = self.any_title(call, owns, target)?.unwrap_or(Value::Null);
                            call.records.push(target.clone());
                            shown.push(json!({ "object": target, "title": title }));
                        }
                        // One that leads to records of several types names none of them.
                        let types: BTreeSet<&str> = targets.iter().filter_map(|o| o.split_once('/')).map(|(ty, _)| ty).collect();
                        let to = l.to.or_else(|| types.first().copied().filter(|_| types.len() == 1));
                        links.push(json!({
                            "part": item("links", l.name),
                            "link": l.name,
                            "to": to,
                            "cardinality": if l.many { "many" } else { "one" },
                            "meaning": l.meaning,
                            "count": targets.len(),
                            "first": shown,
                            "follow": { "tool": "linked", "args": { "object": object, "link": l.name } },
                        }));
                    }
                    json!({ "part": part("links"), "links": links })
                }
                "measures" => {
                    let measures: Vec<Value> = t
                        .measures
                        .iter()
                        .map(|m| {
                            let mut v = json!({ "part": item("measures", m.name), "name": m.name, "meaning": m.meaning, "returns": m.returns, "value": own.measures.get(m.name).cloned().unwrap_or(Value::Null), "read": { "tool": "compute", "args": { "object": object, "function": m.name } } });
                            if let Some(unit) = m.unit {
                                v["unit"] = json!(unit);
                            }
                            v
                        })
                        .collect();
                    json!({ "part": part("measures"), "measures": measures })
                }
                "signals" => json!({ "part": part("signals"), "open": [], "past": [] }),
                "history" => {
                    // Newest first. Two at the same moment, such as a decline and the end it brings, keep their order.
                    let mut events: Vec<(String, usize, Value)> = own
                        .history
                        .iter()
                        .enumerate()
                        .map(|(n, (key, at, event))| {
                            let mut event = event.clone();
                            event["part"] = json!(item("history", key));
                            (at.clone(), n, event)
                        })
                        .collect();
                    events.sort_by(|a, b| (&b.0, b.1).cmp(&(&a.0, a.1)));
                    json!({ "part": part("history"), "events": events.into_iter().map(|(_, _, e)| e).collect::<Vec<_>>() })
                }
                "actions" => json!({ "part": part("actions"), "actions": [], "runs": own.runs }),
                _ => continue,
            };
            let mut value = value;
            for (key, extra) in own.more.get(p.as_str()).into_iter().flatten() {
                value[key] = extra.clone();
            }
            out[p.as_str()] = value;
        }
        Ok(out)
    }

    /// One field of a record, by name: a value, a measure, a link's records, `count(link)`, or a value of what a `one`
    /// link to another of Sepia's own types leads to.
    fn own_field(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, own: &Own, field: &str) -> Result<Value, Refusal> {
        if let Some(v) = own.values.get(field).or_else(|| own.measures.get(field)) {
            return Ok(v.clone());
        }
        if t.prop(field).is_some() || t.measure(field).is_some() {
            return Ok(Value::Null);
        }
        if let Some(inner) = field.strip_prefix("count(").and_then(|f| f.strip_suffix(')'))
            && t.link(inner).is_some_and(|l| l.many)
        {
            return Ok(json!(own.links.get(inner).map_or(0, Vec::len)));
        }
        if let Some(l) = t.link(field) {
            let targets = own.links.get(l.name).cloned().unwrap_or_default();
            return Ok(if l.many { json!(targets.into_iter().take(LONGEST_LIST).collect::<Vec<_>>()) } else { targets.first().map(|o| json!(o)).unwrap_or(Value::Null) });
        }
        if let Some((link, inner)) = field.split_once('.')
            && let Some(l) = t.link(link).filter(|l| !l.many)
            && let Some(target) = l.to.and_then(own_type)
            && (target.prop(inner).is_some() || target.measure(inner).is_some())
        {
            let Some(to) = own.links.get(l.name).and_then(|v| v.first()).cloned() else { return Ok(Value::Null) };
            let (_, id) = to.split_once('/').unwrap_or_default();
            let found = self.own_one(call, owns, target, id).ok();
            return Ok(found.and_then(|o| o.values.get(inner).or_else(|| o.measures.get(inner)).cloned()).unwrap_or(Value::Null));
        }
        Err(Refusal::new("unknown_field", format!("A {} has no `{field}`.", t.name), format!("Use one of: {}.", own_names(t).join(", "))))
    }

    /// The records of a set, picked out the way `query` picks a model's records: `ids`, words in `text`, the link it
    /// came by in `via`, and a `filter`, all over what the reader may see.
    fn own_set(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<(Vec<Own>, bool), Refusal> {
        // There can be any number of documents, so the store picks these out, and only a filter reads what it found.
        if t.name == "Document" {
            let (mut set, more) = self.documents_set(call, args)?;
            in_iso(t.name, &mut set);
            self.own_filtered(owns, t, args, &mut set)?;
            return Ok((set, more));
        }
        self.own_rows(call, owns, t.name)?;
        let (mut set, more) = owns.rows.get(t.name).map(|(rows, more)| (rows.clone(), *more)).unwrap_or_default();
        if let Some(ids) = args.get("ids").filter(|v| !v.is_null()) {
            let ids: BTreeSet<&str> = ids.as_array().ok_or_else(|| Refusal::new("bad_ids", "`ids` is a list of record ids.", "Give `ids` as a list of ids."))?.iter().filter_map(Value::as_str).collect();
            set.retain(|o| ids.contains(o.id.as_str()));
        }
        if let Some(text) = optional_string(args, "text").map(str::trim).filter(|s| !s.is_empty()) {
            let words = text.to_lowercase();
            set.retain(|o| own_words(t, o).contains(&words));
        }
        if let Some(via) = args.get("via").filter(|v| !v.is_null()) {
            let (to, ids) = self.own_via(call, owns, via, 1, Some(t.name))?;
            if to != t.name {
                return Err(Refusal::new("wrong_type", format!("That link leads to {to}, not {}.", t.name), format!("Ask for type `{to}`.")));
            }
            set.retain(|o| ids.contains(&o.id));
        }
        self.own_filtered(owns, t, args, &mut set)?;
        Ok((set, more))
    }

    /// Keeps the records of a set its `filter` holds for.
    fn own_filtered(&mut self, owns: &mut Owns, t: &'static OwnType, args: &Value, set: &mut Vec<Own>) -> Result<(), Refusal> {
        if let Some(filter) = optional_string(args, "filter") {
            let today = self.clock(owns)?;
            let expr = own_cel::parse(filter, &Fields { t, own: None, clock: today }, "filter")?;
            set.retain(|o| own_cel::holds(&expr, &Fields { t, own: Some(o), clock: today }));
        }
        Ok(())
    }

    /// The ids a link leads to from every record of a set of Sepia's own things, and the type they're of: `wanted`,
    /// when the link leads to records of several types and that's one of them.
    pub(crate) fn own_via(&mut self, call: &mut Call<'_>, owns: &mut Owns, via: &Value, hop: usize, wanted: Option<&str>) -> Result<(String, BTreeSet<String>), Refusal> {
        if hop > 6 {
            return Err(Refusal::new("too_many_hops", "A query can follow at most 6 links.", "Follow fewer links."));
        }
        let from = string_arg(via, "type")?;
        let link = string_arg(via, "link")?;
        let t = self.readable_own(call, from)?;
        let l = t.link(link).ok_or_else(|| Refusal::new("unknown_link", format!("{from} has no link `{link}`."), "Use a link from the type's catalog."))?;
        let (set, _) = self.own_set(call, owns, t, via)?;
        let mut targets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for o in &set {
            for object in o.links.get(l.name).into_iter().flatten() {
                if let Some((ty, id)) = object.split_once('/') {
                    targets.entry(ty.to_string()).or_default().insert(id.to_string());
                }
            }
        }
        let to = match l.to {
            Some(to) => to.to_string(),
            // A decision's or a signal's record can be of any type, so the set goes to the one type they share.
            None if targets.len() <= 1 => targets.keys().next().cloned().unwrap_or_default(),
            None if wanted.is_some_and(|ty| targets.contains_key(ty)) => wanted.unwrap_or_default().to_string(),
            None => return Err(Refusal::new("mixed_types", format!("These lead to records of {} types.", targets.len()), "Narrow the set to one `record_type` first.")),
        };
        Ok((to.clone(), targets.remove(&to).unwrap_or_default()))
    }

    /// How many of one of Sepia's own types there are for the reader, as its list says.
    pub(in crate::tools) fn own_total(&mut self, call: &mut Call<'_>, owns: &mut Owns, name: &str) -> Result<Value, Refusal> {
        let t = self.readable_own(call, name)?;
        // Counting signals doesn't take reading each one, with its record's name.
        if name == "Signal" {
            let counted = self.signals_seen(call, "count(*)", "")?;
            return Ok(json!(counted.iter().map(|(_, rows)| rows[0].get::<_, i64>(0)).sum::<i64>().min(MOST_OWN as i64)));
        }
        Ok(self.own_query(call, owns, t, &json!({ "limit": 0, "fields": [] }))?["total"].take())
    }

    fn own_query(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let limit = args.get("limit").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(DEFAULT_LIMIT).clamp(0, MOST_LIMIT);
        let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
        // A page of decisions, newest first, as a list and every count reads them: each run is checked, and only the
        // page is read in full, so a count doesn't read every run there is.
        let (page, total, more) = if t.name == "Decision" && only_paged(args) {
            let (ids, more) = self.listed_runs(call)?;
            let wanted: Vec<i64> = ids.iter().skip(offset).take(limit).copied().collect();
            let page = if wanted.is_empty() { Vec::new() } else { self.decisions_of(call, owns, Runs::Ids(&wanted))? };
            (page, ids.len(), more)
        } else if t.name == "Document" && ["filter", "sort"].iter().all(|k| args.get(*k).is_none_or(Value::is_null)) {
            // Documents newest first, a page at a time, however many there are.
            let wheres = self.documents_picked(call, args)?;
            let mut page = self.load_documents(call, &wheres, limit, offset)?;
            in_iso(t.name, &mut page);
            (page, self.documents_counted(&wheres)?, false)
        } else {
            let (mut set, more) = self.own_set(call, owns, t, args)?;
            if let Some(sort) = optional_string(args, "sort") {
                let clock = self.clock(owns)?;
                let expr = own_cel::parse(sort, &Fields { t, own: None, clock }, "sort")?;
                let descending = args.get("descending").and_then(Value::as_bool).unwrap_or(false);
                let mut keyed: Vec<(Ev, Own)> = set.into_iter().map(|o| (own_cel::eval(&expr, &Fields { t, own: Some(&o), clock }), o)).collect();
                // Empty values go last either way, as for a model's types.
                keyed.sort_by(|(a, _), (b, _)| match (a, b) {
                    (Ev::Null, Ev::Null) => std::cmp::Ordering::Equal,
                    (Ev::Null, _) => std::cmp::Ordering::Greater,
                    (_, Ev::Null) => std::cmp::Ordering::Less,
                    _ => {
                        let order = own_cel::compare(a, b).unwrap_or(std::cmp::Ordering::Equal);
                        if descending { order.reverse() } else { order }
                    }
                });
                set = keyed.into_iter().map(|(_, o)| o).collect();
            }
            let total = set.len();
            (set.into_iter().skip(offset).take(limit).collect::<Vec<_>>(), total, more)
        };
        let fields: Vec<String> = match args.get("fields").and_then(Value::as_array) {
            Some(list) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            None => t.key.iter().map(|k| k.to_string()).collect(),
        };
        let mut records = Vec::new();
        for o in &page {
            let mut values = Map::new();
            for f in &fields {
                values.insert(f.clone(), self.own_field(call, owns, t, o, f)?);
            }
            let object = format!("{}/{}", t.name, o.id);
            call.records.push(object.clone());
            records.push(json!({ "object": object, "title": o.title, "fields": values }));
        }
        let mut out = json!({ "type": t.name, "total": total, "returned": records.len(), "records": records, "counts_only_what_you_may_read": true });
        if more {
            out["more"] = json!(true);
        }
        Ok(out)
    }

    fn own_search(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let asked = string_arg(args, "query")?.trim().to_lowercase();
        let words: Vec<String> = asked.split_whitespace().map(str::to_string).collect();
        // Documents are found by their names among all of them, not only the newest.
        if t.name == "Document" {
            let found = self.documents_set(call, &json!({ "text": asked }))?;
            owns.rows.insert(t.name, found);
        }
        self.own_rows(call, owns, t.name)?;
        let mut found: Vec<(usize, &Own)> = Self::rows_of(owns, t.name)
            .iter()
            .filter_map(|o| {
                let text = own_words(t, o);
                let whole = text.contains(&asked);
                let all = !words.is_empty() && words.iter().all(|w| text.contains(w.as_str()));
                (whole || all).then_some((usize::from(!whole), o))
            })
            .collect();
        found.sort_by_key(|(rank, _)| *rank);
        let more = found.len() > MOST_FOUND;
        let results: Vec<Value> = found.iter().take(MOST_FOUND).map(|(_, o)| json!({ "object": format!("{}/{}", t.name, o.id), "title": o.title, "matched": ["words"] })).collect();
        for r in &results {
            call.records.push(r["object"].as_str().unwrap_or_default().to_string());
        }
        let mut out = json!({ "results": results });
        if more {
            out["more"] = json!(true);
        }
        Ok(out)
    }

    fn own_linked(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let given = string_arg(args, "object")?;
        let link = string_arg(args, "link")?;
        let (_, id) = given.split_once('/').unwrap_or_default();
        let own = self.own_one(call, owns, t, id)?;
        let l = t.link(link).ok_or_else(|| Refusal::new("unknown_link", format!("{} has no link `{link}`.", t.name), "Use a link from the type's catalog."))?;
        let targets = own.links.get(l.name).cloned().unwrap_or_default();
        match l.to.and_then(own_type) {
            Some(target) => {
                let ids: Vec<Value> = targets.iter().filter_map(|o| o.split_once('/')).map(|(_, id)| json!(id)).collect();
                let mut asked = args.clone();
                asked["type"] = json!(target.name);
                asked["ids"] = json!(ids);
                self.own_query(call, owns, target, &asked)
            }
            None => {
                let mut records = Vec::new();
                for object in &targets {
                    if let Some(title) = self.any_title(call, owns, object)? {
                        call.records.push(object.clone());
                        records.push(json!({ "object": object, "title": title, "fields": {} }));
                    }
                }
                let ty = targets.first().and_then(|o| o.split_once('/')).map(|(ty, _)| ty.to_string());
                Ok(json!({ "type": ty, "total": records.len(), "returned": records.len(), "records": records }))
            }
        }
    }

    /// The records around a document in the graph: what it's filed on, and what it mentions, of those the reader may
    /// read.
    fn document_around(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let given = string_arg(args, "object")?;
        let (_, id) = given.split_once('/').unwrap_or_default();
        let own = self.own_one(call, owns, t, id)?;
        let object = format!("{}/{}", t.name, own.id);
        let per_link = args.get("per_link").and_then(Value::as_u64).unwrap_or(25).clamp(1, 100) as usize;
        let only: Option<Vec<&str>> = args.get("links").and_then(Value::as_array).map(|l| l.iter().filter_map(Value::as_str).collect());
        call.records.push(object.clone());
        let mut links = Vec::new();
        for l in t.links.iter().filter(|l| only.as_ref().is_none_or(|o| o.contains(&l.name))) {
            let mut by_type: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
            for target in own.links.get(l.name).into_iter().flatten() {
                by_type.entry(target.split_once('/').map_or("", |(ty, _)| ty)).or_default().push(target);
            }
            for (ty, targets) in by_type {
                let mut records = Vec::new();
                for target in targets.iter().take(per_link) {
                    let title = self.any_title(call, owns, target)?.unwrap_or(Value::Null);
                    call.records.push(target.to_string());
                    let ids = [target[ty.len() + 1..].to_string()];
                    let flags = self.flags_on(call, ty, &ids)?.remove(&ids[0]).unwrap_or_default();
                    records.push(json!({ "object": target, "title": title, "flags": flags }));
                }
                links.push(json!({ "link": l.name, "to": ty, "cardinality": "many", "total": targets.len(), "records": records }));
            }
        }
        Ok(json!({ "object": object, "type": t.name, "title": own.title, "flags": [], "links": links }))
    }

    fn own_compute(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let given = string_arg(args, "object")?;
        let function = string_arg(args, "function")?;
        let (_, id) = given.split_once('/').unwrap_or_default();
        let own = self.own_one(call, owns, t, id)?;
        let m = t.measure(function).ok_or_else(|| Refusal::new("unknown_function", format!("A {} has no measure `{function}`.", t.name), format!("Use one of: {}.", t.measures.iter().map(|m| m.name).collect::<Vec<_>>().join(", "))))?;
        let object = format!("{}/{}", t.name, own.id);
        call.records.push(object.clone());
        Ok(json!({ "object": object, "function": m.name, "value": own.measures.get(m.name).cloned().unwrap_or(Value::Null) }))
    }

    /// A metric over a set of Sepia's own things: how many there are, or one of the type's own, by a group if asked.
    fn own_metric(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let name = string_arg(args, "name")?;
        let (_, function) = name.split_once('.').ok_or_else(|| Refusal::new("unknown_metric", format!("There's no metric `{name}`."), "Name it as Type.function."))?;
        let (meaning, unit) = match t.metrics.iter().find(|m| m.name == function) {
            Some(m) => (m.meaning, m.unit),
            None if function == "count" => ("How many of these records there are.", None),
            None => return Err(Refusal::new("unknown_metric", format!("There's no metric `{name}` that you can read."), format!("Use {}.count{}.", t.name, t.metrics.iter().map(|m| format!(" or {}.{}", t.name, m.name)).collect::<String>()))),
        };
        let mut out = json!({ "metric": name, "meaning": meaning, "counts_only_what_you_may_read": true });
        if let Some(unit) = unit {
            out["unit"] = json!(unit);
        }
        // How many documents there are is counted by the store, past the most a set reads.
        if t.name == "Document" && function == "count" && ["filter", "group_by"].iter().all(|k| args.get(*k).is_none_or(Value::is_null)) {
            let wheres = self.documents_picked(call, args)?;
            out["value"] = json!(self.documents_counted(&wheres)?);
            return Ok(out);
        }
        let (set, _) = self.own_set(call, owns, t, args)?;
        let Some(group_by) = optional_string(args, "group_by") else {
            out["value"] = own_set_value(function, &set.iter().collect::<Vec<_>>());
            return Ok(out);
        };
        let clock = self.clock(owns)?;
        let expr = own_cel::parse(group_by, &Fields { t, own: None, clock }, "group")?;
        let mut groups: BTreeMap<String, (Value, Vec<&Own>)> = BTreeMap::new();
        for o in &set {
            let key = ev_json(own_cel::eval(&expr, &Fields { t, own: Some(o), clock }));
            groups.entry(key.to_string()).or_insert_with(|| (key, Vec::new())).1.push(o);
        }
        let total = groups.len();
        let mut listed: Vec<(Value, Value, Option<Value>)> = Vec::new();
        for (_, (key, members)) in groups {
            let title = match key.as_str() {
                Some(object) if object.contains('/') => self.any_title(call, owns, object)?,
                _ => None,
            };
            listed.push((key, own_set_value(function, &members), title));
        }
        listed.sort_by(|a, b| b.1.as_f64().unwrap_or(f64::MIN).total_cmp(&a.1.as_f64().unwrap_or(f64::MIN)).then_with(|| a.0.to_string().cmp(&b.0.to_string())));
        let groups: Vec<Value> = listed
            .into_iter()
            .take(LONGEST_LIST)
            .map(|(group, value, title)| {
                let mut entry = json!({ "group": group, "value": value });
                if let Some(title) = title {
                    entry["title"] = title;
                }
                entry
            })
            .collect();
        out["groups"] = json!(groups);
        out["groups_total"] = json!(total);
        Ok(out)
    }

    /// How the values of a set spread, for Explore, in the same shape as for a model's types.
    fn own_spread(&mut self, call: &mut Call<'_>, owns: &mut Owns, t: &'static OwnType, args: &Value) -> Result<Value, Refusal> {
        let top = args.get("top").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(5).clamp(1, 50);
        let (set, _) = self.own_set(call, owns, t, args)?;
        let by: Vec<String> = match args.get("by").and_then(Value::as_array) {
            Some(list) => list.iter().filter_map(Value::as_str).map(str::to_string).take(16).collect(),
            None => t
                .props
                .iter()
                .filter(|p| !p.written && (matches!(p.ty, "enum" | "boolean") || (p.ty == "string" && t.key.contains(&p.name))))
                .map(|p| p.name.to_string())
                .chain(t.links.iter().filter(|l| !l.many && l.to.is_some()).map(|l| l.name.to_string()))
                .take(8)
                .collect(),
        };
        let mut spreads = Vec::new();
        for path in by {
            let kind = t.kind_of(&path).or_else(|| t.link(&path).filter(|l| !l.many).map(|_| "link"));
            let Some(kind) = kind else {
                return Err(Refusal::new("unknown_member", format!("A {} has no `{path}`.", t.name), format!("Use one of: {}.", own_names(t).join(", "))));
            };
            if t.prop(&path).is_some_and(|p| p.written) {
                call.withheld.push(format!("{}.{path}", t.name));
                spreads.push(json!({ "by": path, "cant_spread": "It's written by someone, so it isn't counted by value." }));
                continue;
            }
            let value_of = |o: &Own| -> Value {
                match kind {
                    "link" => o.links.get(path.as_str()).and_then(|l| l.first()).map(|s| json!(s)).unwrap_or(Value::Null),
                    _ => o.values.get(&path).or_else(|| o.measures.get(&path)).cloned().unwrap_or(Value::Null),
                }
            };
            match kind {
                "enum" | "boolean" | "string" | "link" => {
                    let mut counts: BTreeMap<String, (Value, i64)> = BTreeMap::new();
                    for o in &set {
                        let v = value_of(o);
                        counts.entry(v.to_string()).or_insert((v, 0)).1 += 1;
                    }
                    let mut ordered: Vec<(Value, i64)> = counts.into_values().collect();
                    ordered.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_string().cmp(&b.0.to_string())));
                    let all: i64 = ordered.iter().map(|(_, n)| n).sum();
                    let groups = ordered.len();
                    let mut values = Vec::new();
                    let mut shown = 0;
                    for (v, n) in ordered.into_iter().take(top) {
                        shown += n;
                        let mut entry = json!({ "value": v, "count": n });
                        if kind == "link"
                            && let Some(object) = v.as_str()
                        {
                            entry["title"] = self.any_title(call, owns, object)?.unwrap_or(Value::Null);
                        }
                        values.push(entry);
                    }
                    let mut spread = json!({ "by": path, "shape": "values", "values": values });
                    if groups > values.len() {
                        spread["more"] = json!({ "values": groups - values.len(), "count": all - shown });
                    }
                    spreads.push(spread);
                }
                "integer" | "decimal" => {
                    let whole = kind == "integer";
                    let numbers: Vec<f64> = set.iter().filter_map(|o| value_of(o).as_f64()).collect();
                    let empty = set.len() - numbers.len();
                    spreads.push(json!({ "by": path, "shape": "ranges", "date": false, "whole": whole, "ranges": ranges(&numbers, whole), "empty": empty, "withheld_count": 0 }));
                }
                _ => spreads.push(json!({ "by": path, "cant_spread": "It can't be counted by value. Count by a yes or no, a choice, a name, a number or a `one` link." })),
            }
        }
        Ok(json!({ "type": t.name, "total": set.len(), "spreads": spreads, "counts_only_what_you_may_read": true }))
    }
}
