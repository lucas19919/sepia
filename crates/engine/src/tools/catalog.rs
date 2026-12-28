//! The model as somebody may see it: its types, and what each of their members is.

use super::*;

impl Engine<'_> {
    /// Where a record came from: its source records, the IDs it has replaced, and which record gave each
    /// value the actor can read.
    pub(super) fn provenance(&mut self, call: &Call<'_>, ty: &str, id: &str, out: &mut Value) -> Result<(), Refusal> {
        let latest = "(SELECT max(id) FROM sepia.syncs)";
        let rows = self.rows(
            &format!("SELECT source_id, source, last_seen = {latest} FROM sepia.identity WHERE object_type = $1 AND object_id = $2 ORDER BY source_id"),
            &[&ty, &id],
        )?;
        let records: Vec<Value> = rows.iter().map(|r| json!({ "id": r.get::<_, String>(0), "source": r.get::<_, String>(1), "present": r.get::<_, bool>(2) })).collect();
        if !records.is_empty() {
            out["source_records"] = json!(records);
        }
        let merged = self.rows("SELECT from_id FROM sepia.merges WHERE object_type = $1 AND into_id = $2 ORDER BY from_id", &[&ty, &id])?;
        if !merged.is_empty() {
            out["merged_from"] = json!(merged.iter().map(|r| r.get::<_, String>(0)).collect::<Vec<_>>());
        }
        let stored = self.rows(&format!("SELECT _sources FROM {} WHERE _id = $1", table(ty)), &[&id])?;
        if let Some(Value::Object(sources)) = stored.first().and_then(|r| r.get::<_, Option<Value>>(0)) {
            let readable: Map<String, Value> =
                sources.into_iter().filter(|(name, _)| call.actor.clearance.covers(&self.checker.member_need(ty, name))).collect();
            out["value_sources"] = Value::Object(readable);
        }
        Ok(())
    }

    pub(super) fn describe_member(&self, call: &Call<'_>, ty: &str, name: &str) -> Option<Value> {
        let t = self.object_type(ty)?;
        if !call.actor.clearance.covers(&self.checker.member_need(ty, name)) {
            return None;
        }
        if let Some(p) = t.properties.get(name) {
            let mut out = json!({ "name": name, "kind": "property", "type": p.ty });
            if let Some(unit) = &p.unit {
                out["unit"] = json!(unit);
            }
            if !p.values.is_empty() {
                out["values"] = json!(p.values);
            }
            // The words the firm wrote, for what its name can't say, such as a header in Russian.
            if let Some(label) = crate::drop::label_of(name, &p.aliases) {
                out["label"] = json!(label);
            }
            let words = crate::drop::value_labels(&p.meaning, &p.values);
            if !words.is_empty() {
                out["value_labels"] = json!(words);
            }
            return Some(out);
        }
        if let Some(f) = t.functions.get(name) {
            let kind = if f.over == "set" { "metric" } else { "function" };
            let mut out = json!({ "name": name, "kind": kind, "returns": f.returns });
            if let Some(of) = &f.of {
                out["of"] = json!(of);
            }
            if let Some(unit) = &f.unit {
                out["unit"] = json!(unit);
            }
            return Some(out);
        }
        match self.checker.member(ty, name) {
            Mem::One(to) => {
                let mut out = json!({ "name": name, "kind": "link", "to": to, "cardinality": "one" });
                if let Some(label) = t.links.get(name).and_then(|l| crate::drop::label_of(name, &l.aliases)) {
                    out["label"] = json!(label);
                }
                Some(out)
            }
            Mem::Many(to) => Some(json!({ "name": name, "kind": "link", "to": to, "cardinality": "many" })),
            _ => None,
        }
    }

    /// A type's members, and how many it isn't showing, so nobody concludes that what's hidden isn't there.
    pub(super) fn describe_type(&self, call: &Call<'_>, ty: &str) -> Value {
        let names = self.checker.member_names(ty);
        let members: Vec<Value> = names.iter().filter_map(|m| self.describe_member(call, ty, m)).collect();
        json!({ "members": members, "members_you_cant_read": names.len() - members.len() })
    }

    /// The titles of records, so a screen can name a link instead of showing its id. A record the actor can't read is
    /// left out, the same as one that doesn't exist.
    pub(super) fn titles(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let objects: Vec<String> = args["objects"].as_array().into_iter().flatten().filter_map(Value::as_str).take(100).map(str::to_string).collect();
        let mut out = Map::new();
        out.extend(self.titles_by_object(call, &objects)?);
        self.own_titles(call, &objects, &mut out)?;
        Ok(json!({ "titles": out }))
    }

    /// Every type the actor can read, with what it means, how it's named and shown, and the members it can read,
    /// each with its meaning. A member it can't read isn't listed, but how many there are is.
    pub(super) fn catalog(&self, call: &Call<'_>) -> Value {
        let mut types = Vec::new();
        for (name, t) in &self.compiled.ontology.object_types {
            if !call.actor.clearance.covers(&self.checker.read_need(name)) {
                continue;
            }
            let described = self.describe_type(call, name);
            let members: Vec<Value> = described["members"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|member| {
                    let mut member = member.clone();
                    let key = member["name"].as_str().unwrap_or_default().to_string();
                    let meaning = t.properties.get(&key).map(|p| p.meaning.clone()).or_else(|| t.functions.get(&key).map(|f| f.meaning.clone())).or_else(|| t.links.get(&key).map(|l| l.meaning.clone()));
                    if let Some(meaning) = meaning.filter(|m| !m.is_empty()) {
                        member["meaning"] = json!(meaning);
                    }
                    member
                })
                .collect();
            // The actions they may run, so a screen can offer one for many records at once.
            let actions: Vec<Value> = t
                .actions
                .iter()
                .filter(|(action, _)| call.actor.clearance.covers(&self.run_need(name, action)))
                .map(|(action, a)| {
                    let params: Vec<Value> = a
                        .params
                        .iter()
                        .map(|(param, p)| json!({ "name": param, "type": p.ty, "meaning": p.meaning, "required": p.required, "unit": p.unit, "values": p.values, "of": p.of }))
                        .collect();
                    json!({ "name": action, "meaning": a.meaning, "use_when": a.use_when, "target": a.target, "eyes": self.eyes_for(call, name, action), "params": params })
                })
                .collect();
            types.push(json!({
                "name": name,
                // What people read, when the type's own name can't say it.
                "label": crate::drop::type_label(name, &t.aliases),
                "meaning": t.meaning,
                "aliases": t.aliases,
                "title": t.title,
                // The icon the model names for the type, for screens to draw. Screens draw one from its shape without it.
                "icon": t.icon,
                "actions": actions,
                // The flags it raises, which an agent can be set to handle.
                "rules": t.rules.iter()
                    .filter(|(rule, r)| r.kind == "flag" && call.actor.clearance.covers(&self.checker.member_need(name, rule)))
                    .map(|(rule, r)| json!({ "name": rule, "meaning": r.meaning, "severity": r.severity, "suggests": r.suggests }))
                    .collect::<Vec<_>>(),
                "key_properties": t.key_properties.iter().filter(|k| call.actor.clearance.covers(&self.checker.member_need(name, k))).collect::<Vec<_>>(),
                // What the model says a person's page for one of these shows first. Only for screens: an agent asks
                // for the parts it needs. A measure the reader can't read isn't named.
                "shows_first": {
                    "parts": t.shows_first.parts,
                    "measures": t.shows_first.measures.iter().filter(|m| call.actor.clearance.covers(&self.checker.member_need(name, m))).collect::<Vec<_>>(),
                },
                // The questions the model was written to answer, as a place to start, when the actor may read every part
                // each one uses, so a question never names something they can't see.
                "questions": t.tests.iter()
                    .filter(|test| test.uses.iter().all(|used| {
                        let (owner, member) = used.split_once('.').unwrap_or((name, used));
                        self.object_type(owner).is_some() && call.actor.clearance.covers(&self.checker.read_need(owner)) && call.actor.clearance.covers(&self.checker.member_need(owner, member))
                    }))
                    .map(|test| test.question.clone())
                    .collect::<Vec<_>>(),
                "members": members,
                "members_you_cant_read": described["members_you_cant_read"],
            }));
        }
        // Sepia's own things come after the model's, the same in every model.
        types.extend(self.own_catalog(call));
        json!({ "types": types })
    }
}
