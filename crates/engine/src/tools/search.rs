//! Searching the records and the model, by words and by meaning.

use super::*;

/// Words that say nothing about what's being looked for.
const COMMON: [&str; 42] = [
    "a", "an", "and", "are", "at", "be", "can", "do", "does", "for", "from", "get", "has", "have", "how", "if", "in", "is", "it", "its", "many", "me", "much",
    "of", "on", "or", "our", "right", "the", "this", "to", "us", "was", "we", "what", "when", "where", "which", "who", "will", "with", "you",
];

pub(super) fn tokens(text: &str) -> Vec<String> {
    words_of_name(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 1 && !COMMON.contains(w))
        .map(|w| w.strip_suffix('s').filter(|s| s.len() > 2).unwrap_or(w).to_string())
        .collect()
}

/// Combines ranked lists, so something high on any list does well, and something on several does better.
pub(super) fn fuse(lists: &[(f64, Vec<String>)]) -> Vec<String> {
    let mut scores: Vec<(String, f64)> = Vec::new();
    for (weight, list) in lists {
        for (rank, item) in list.iter().enumerate() {
            let score = weight / (60.0 + rank as f64);
            match scores.iter_mut().find(|(name, _)| name == item) {
                Some(entry) => entry.1 += score,
                None => scores.push((item.clone(), score)),
            }
        }
    }
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    scores.into_iter().map(|(name, _)| name).collect()
}

pub(super) fn search_model_definition() -> Value {
    json!({
        "name": "search_model",
        "description": "Finds object types, properties, links, functions, metrics, rules and actions by what they mean. Ask in your own words, in any language. Start here: it shows the names to use in every other tool, what each thing means, and what's related to it. It only finds what you can read.",
        "inputSchema": { "type": "object", "properties": { "query": { "type": "string" } }, "required": ["query"] }
    })
}

pub(super) fn search_definition() -> Value {
    json!({
        "name": "search",
        "description": "Finds records by an exact identifier, the words in their titles, or what they mean, in any language, and in `passages` what documents and email say about it, each with its citation or its thread. Give a type to look in just that type's records. For a question with conditions, such as open orders from one supplier, use `query` instead.",
        "inputSchema": { "type": "object", "properties": { "query": { "type": "string" }, "type": { "type": "string" } }, "required": ["query"] }
    })
}

impl Engine<'_> {
    pub(super) fn search_model(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let query = string_arg(args, "query")?;
        let words = tokens(query);
        let catalog = self.compiled.model["catalog"].as_array().cloned().unwrap_or_default();
        let mut scored: Vec<(usize, String)> = Vec::new();
        for entry in catalog {
            let name = entry["name"].as_str().unwrap_or_default().to_string();
            let need = &entry["requires"];
            let level = self.compiled.ontology.levels.iter().position(|l| Some(l.as_str()) == need["level"].as_str()).unwrap_or(0);
            let compartments = need["compartments"].as_array().map(|c| c.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
            if !call.actor.clearance.covers(&sepia_ontology::check::Need { level, compartments }) {
                continue;
            }
            let aliases: String = entry["aliases"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            let (named, called, meaning) = (tokens(&name), tokens(&aliases), tokens(entry["meaning"].as_str().unwrap_or_default()));
            let score: usize = words
                .iter()
                .map(|w| 3 * usize::from(named.contains(w)) + 3 * usize::from(called.contains(w)) + usize::from(meaning.contains(w)))
                .sum();
            // Asking for something by its whole name means that, over anything that merely mentions it.
            let score = score + if named == words { 10 } else { 0 };
            if score > 0 {
                scored.push((score, name));
            }
        }
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        let outright = scored.first().filter(|(score, _)| *score >= 10).map(|(_, name)| name.clone());
        let by_words: Vec<String> = scored.into_iter().map(|(_, name)| name).collect();
        let (by_meaning, understood) = self.model_by_meaning(call, query)?;
        let mut found = fuse(&[(1.0, by_words), (1.0, by_meaning)]);
        if let Some(name) = outright {
            found.retain(|other| other != &name);
            found.insert(0, name);
        }
        let more = found.len() > MOST_FOUND;
        let catalog = self.compiled.model["catalog"].as_array().cloned().unwrap_or_default();
        let mut results = Vec::new();
        for name in found.into_iter().take(MOST_FOUND) {
            let Some(entry) = catalog.iter().find(|e| e["name"] == name.as_str()) else { continue };
            let mut found = json!({ "kind": entry["kind"], "name": name, "meaning": entry["meaning"] });
            if entry["aliases"].as_array().is_some_and(|a| !a.is_empty()) {
                found["aliases"] = entry["aliases"].clone();
            }
            match name.split_once('.') {
                None => {
                    let described = self.describe_type(call, &name);
                    found["members"] = described["members"].clone();
                    found["members_you_cant_read"] = described["members_you_cant_read"].clone();
                }
                Some((ty, member)) => {
                    if let Some(detail) = self.describe_member(call, ty, member) {
                        for key in ["type", "returns", "of", "unit", "values", "to"] {
                            if let Some(v) = detail.get(key) {
                                found[key] = v.clone();
                            }
                        }
                    }
                    let related = self.related(call, ty, member);
                    if !related.is_empty() {
                        found["related"] = json!(related);
                    }
                }
            }
            results.push(found);
        }
        // Sepia's own types that match, after the model's.
        let mut own = self.own_model_search(call, &words);
        own.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        let room = MOST_FOUND.saturating_sub(results.len());
        let more = more || own.len() > room;
        results.extend(own.into_iter().take(room).map(|(_, found)| found));
        let types: Vec<&String> = self.compiled.ontology.object_types.keys().filter(|ty| self.can_read_type(call.actor, ty)).collect();
        let mut out = json!({ "results": results, "types_you_can_read": types, "sepias_own_types": self.own_type_names(call) });
        if more {
            out["more"] = json!(true);
        }
        if !understood {
            out["searched_by_meaning"] = json!(false);
        }
        Ok(out)
    }

    /// What a part of the model builds on, and the links of its type, which are how to reach further.
    fn related(&self, call: &Call<'_>, ty: &str, member: &str) -> Vec<String> {
        let mut related: Vec<String> = Vec::new();
        let reads = self.checker.reads.borrow();
        for read in reads.get(&format!("{ty}.{member}")).into_iter().flatten() {
            if let Read::Member { ty: owner, name } = read
                && name != "source_missing"
                && call.actor.clearance.covers(&self.checker.member_need(owner, name))
            {
                related.push(format!("{owner}.{name}"));
            }
        }
        for name in self.checker.member_names(ty) {
            if matches!(self.checker.member(ty, &name), Mem::One(_) | Mem::Many(_)) && call.actor.clearance.covers(&self.checker.member_need(ty, &name)) {
                related.push(format!("{ty}.{name}"));
            }
        }
        let own = format!("{ty}.{member}");
        related.retain(|name| name != &own);
        related.dedup();
        let mut seen = Vec::new();
        related.retain(|name| {
            let new = !seen.contains(name);
            seen.push(name.clone());
            new
        });
        related
    }

    /// The nearest parts of the model by meaning, and whether that search could run. Only what the actor
    /// can read is ever compared.
    fn model_by_meaning(&mut self, call: &mut Call<'_>, query: &str) -> Result<(Vec<String>, bool), Refusal> {
        let version = self.compiled.version.clone();
        let embedder = self.embedder();
        let made_with = embedder.as_ref().map(Embedder::name).unwrap_or_default();
        let there = self.rows("SELECT 1 FROM sepia.model_search WHERE version = $1 AND embedding IS NOT NULL AND embedded_with = $2 LIMIT 1", &[&version, &made_with])?;
        if there.is_empty() {
            return Ok((Vec::new(), true));
        }
        let Some(vector) = self.query_vector(call, embedder.as_ref(), query) else { return Ok((Vec::new(), false)) };
        let closest = embedder.as_ref().map(Embedder::closest).unwrap_or(embed::CLOSEST);
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let rows = self.rows(
            &format!(
                "SELECT name FROM sepia.model_search
                 WHERE version = $1 AND level <= $2 AND compartments <@ $3 AND embedding IS NOT NULL AND embedded_with = $5 AND embedding <=> $4::text::vector < {closest}
                 ORDER BY embedding <=> $4::text::vector LIMIT {}",
                MOST_FOUND * 2,
            ),
            &[&version, &level, &held, &vector, &made_with],
        )?;
        Ok((rows.iter().map(|r| r.get(0)).collect(), true))
    }

    /// Whatever this store is set to embed with. If that can't be worked out, search carries on by words.
    pub(super) fn embedder(&mut self) -> Option<Embedder> {
        match Embedder::for_store(&mut self.client, &self.compiled.ontology.levels) {
            Ok(embedder) => Some(embedder),
            Err(why) => {
                eprintln!("sepia: searching by words only: {why}");
                None
            }
        }
    }

    /// A query as a vector. What someone types can hold anything they can read, so it isn't sent to an endpoint
    /// that may only receive less: a lower level, or fewer compartments. If the model can't run, search carries on by
    /// words and says so. Why goes to the server's log, and holds only the reply's status, never what the provider
    /// wrote back, which could repeat the query.
    pub(super) fn query_vector(&mut self, call: &mut Call<'_>, embedder: Option<&Embedder>, query: &str) -> Option<String> {
        let embedder = embedder.filter(|_| !call.by_words)?;
        // A search looks in several places, and asks the model once.
        if let Some((_, vector)) = call.asked.as_ref().filter(|(asked, _)| asked == query) {
            return vector.clone();
        }
        if embedder.highest_level().is_some_and(|limit| call.actor.clearance.level > limit) {
            return None;
        }
        if embedder.compartments().is_some_and(|held| call.actor.clearance.compartments.iter().any(|c| !held.contains(c))) {
            return None;
        }
        let (vectors, exchange) = embedder.ask(query);
        if let Some(exchange) = exchange {
            let purpose = Purpose { job: "embeddings".to_string(), actor_id: Some(call.actor.id.clone()), session_id: None, level_cap: Some(call.actor.clearance.level as i32) };
            call.model_calls.push((purpose, exchange));
        }
        let vector = match vectors {
            Ok(vectors) => vectors.first().map(|v| embed::as_sql(v)),
            Err(why) => {
                eprintln!("sepia: searching by words only: {why}");
                None
            }
        };
        call.asked = Some((query.to_string(), vector.clone()));
        vector
    }

    /// The nearest records by words and by meaning, as `Type/id`, with what each matched on. Security is
    /// part of the same query, so what's hidden is never ranked.
    fn records_in_index(&mut self, call: &mut Call<'_>, query: &str, only: Option<&str>, by_meaning: bool) -> Result<(Vec<String>, Vec<String>, bool), Refusal> {
        let version = self.compiled.version.clone();
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let readable: Vec<String> = self
            .compiled
            .ontology
            .object_types
            .keys()
            .filter(|ty| only.is_none_or(|o| o == *ty) && self.can_read_type(call.actor, ty))
            .cloned()
            .collect();
        let allowed = "s.version = $1 AND s.level <= $2 AND s.compartments <@ $3 AND s.object_type = ANY($4)";
        let any_word = |config: &str| format!("replace(plainto_tsquery('{config}', $5)::text, '&', '|')::tsquery");
        let words = self.rows(
            &format!(
                "WITH q AS (SELECT {simple} || {english} || {german} || {folded} AS q, {folded} AS folded)
                 SELECT s.object_type || '/' || s.object_id, max(GREATEST(ts_rank_cd(s.words, q.q), ts_rank_cd(s.folded, q.folded))) AS score
                 FROM sepia.search s, q WHERE {allowed} AND (s.words @@ q.q OR s.folded @@ q.folded)
                 GROUP BY 1 ORDER BY score DESC, 1 LIMIT {}",
                MOST_FOUND * 3,
                simple = any_word("simple"),
                english = any_word("english"),
                german = any_word("german"),
                folded = format!("replace(plainto_tsquery('simple', {})::text, '&', '|')::tsquery", sepia_search::folded("$5")),
            ),
            &[&version, &level, &held, &readable, &query],
        )?;
        let by_words: Vec<String> = words.iter().map(|r| r.get(0)).collect();
        if !by_meaning {
            return Ok((by_words, Vec::new(), true));
        }
        let embedder = self.embedder();
        let made_with = embedder.as_ref().map(Embedder::name).unwrap_or_default();
        let there = self.rows("SELECT 1 FROM sepia.search WHERE version = $1 AND embedding IS NOT NULL AND embedded_with = $2 LIMIT 1", &[&version, &made_with])?;
        if there.is_empty() {
            return Ok((by_words, Vec::new(), true));
        }
        let Some(vector) = self.query_vector(call, embedder.as_ref(), query) else { return Ok((by_words, Vec::new(), false)) };
        let closest = embedder.as_ref().map(Embedder::closest).unwrap_or(embed::CLOSEST);
        let near = self.rows(
            &format!(
                "SELECT s.object_type || '/' || s.object_id, s.embedding <=> $5::text::vector AS distance
                 FROM sepia.search s WHERE {allowed} AND s.embedding IS NOT NULL AND s.embedded_with = $6
                 ORDER BY s.embedding <=> $5::text::vector LIMIT {}",
                MOST_FOUND * 3,
            ),
            &[&version, &level, &held, &readable, &vector, &made_with],
        )?;
        let mut by_meaning = Vec::new();
        for row in &near {
            let object: String = row.get(0);
            if row.get::<_, f64>(1) < closest && !by_meaning.contains(&object) {
                by_meaning.push(object);
            }
        }
        Ok((by_words, by_meaning, true))
    }

    /// A screen says `wait: false`: while a model on this machine is still being loaded, it's told what the words alone
    /// find, with `loading`, and asks again for the rest.
    pub(super) fn search(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let asked = crate::text::clean(string_arg(args, "query")?.trim());
        let only = optional_string(args, "type");
        call.by_words = args["wait"] == false && !self.search_ready();
        let mut out = self.search_records(call, &asked, only, true)?;
        // Asked about one type, it's that type's records that are wanted.
        if only.is_none() {
            let shelves = [passages::Shelf::Documents, passages::Shelf::Messages];
            let (found, understood) = self.find_passages(call, &passages::Looking { query: &asked, shelves: &shelves, object: None, document: None, thoroughly: true, limit: MOST_PASSAGES })?;
            if !found.is_empty() {
                out["passages"] = json!(found);
            }
            if !understood {
                out["searched_by_meaning"] = json!(false);
            }
        }
        if call.by_words {
            out["loading"] = json!(true);
        }
        Ok(out)
    }

    /// Whether the models a search uses can answer now. One on this machine that isn't loaded is from here on, so whoever
    /// opens search and types their question doesn't wait for it.
    pub fn search_ready(&mut self) -> bool {
        let embedder = self.embedder().is_none_or(|model| model.ready());
        let reranker = sepia_search::rerank::Reranker::for_store(&mut self.client, &self.compiled.ontology.levels);
        let reranker = !matches!(reranker, Ok(Some((model, _))) if !model.ready());
        embedder && reranker
    }

    /// The newest line of the history now, taken before something works levels out again, for [`Self::search_follows`].
    pub(crate) fn history_mark(&mut self) -> Result<i64, Box<dyn std::error::Error>> {
        sepia_search::index::history_mark(&mut self.client)
    }

    /// After a merge or a match has worked levels out again, brings the search entries of every record that moved since
    /// `mark`, and of what links to it, in line, so a raised record's title isn't found through what links to it.
    pub(crate) fn search_follows(&mut self, mark: i64) -> Result<(), Box<dyn std::error::Error>> {
        sepia_search::index::refresh_since(&mut self.client, self.compiled, &self.checker, mark).map(|_| ())
    }

    /// Records by an exact identifier, the words in their titles, and, if `by_meaning`, what they mean. Search from
    /// anywhere looks by words alone, so typing never sends anything to an embedding model.
    pub(crate) fn search_records(&mut self, call: &mut Call<'_>, asked: &str, only: Option<&str>, by_meaning: bool) -> Result<Value, Refusal> {
        let asked = &crate::text::clean(asked);
        let query = asked.to_lowercase();
        if let Some(ty) = only {
            self.readable_type(call, ty)?;
        }
        let ont = &self.compiled.ontology;
        let level = call.actor.clearance.level as i32;
        // First what matches a value exactly, or a title directly, type by type.
        let mut direct: Vec<(i32, String)> = Vec::new();
        for (ty, t) in &ont.object_types {
            if only.is_some_and(|o| o != ty) || !self.can_read_type(call.actor, ty) {
                continue;
            }
            let readable = |name: &str| call.actor.clearance.covers(&self.checker.member_need(ty, name));
            let title_column = t.properties.get(&t.title).filter(|p| p.ty != "money" && readable(&t.title)).map(|_| ident(&t.title));
            let exact: Vec<String> =
                t.properties.iter().filter(|(n, p)| p.search == "exact" && p.ty != "money" && readable(n)).map(|(n, _)| ident(n)).collect();
            let mut ranks = Vec::new();
            for column in &exact {
                ranks.push(format!("WHEN lower(r.{column}::text) = $1 THEN 0"));
            }
            // The title as it's compared, without its accents, worked out once for each record.
            let mut title = String::new();
            if let Some(column) = &title_column {
                title = format!(" CROSS JOIN LATERAL (SELECT {} AS title, {} AS asked OFFSET 0) f", sepia_search::folded(&format!("r.{column}::text")), sepia_search::folded("$1::text"));
                ranks.push("WHEN f.title = f.asked THEN 1".to_string());
                ranks.push("WHEN starts_with(f.title, f.asked) THEN 2".to_string());
                ranks.push("WHEN position(f.asked in f.title) > 0 THEN 3".to_string());
            }
            if ranks.is_empty() {
                continue;
            }
            let rank = format!("CASE {} END", ranks.join(" "));
            let sql = format!(
                "SELECT r._id, {rank} AS rank FROM {} r{title} WHERE r._level <= $2 AND ({rank}) IS NOT NULL ORDER BY rank, r._id LIMIT {}",
                table(ty),
                MOST_FOUND + 1,
            );
            for row in self.rows(&sql, &[&query, &level])? {
                let id: String = row.get(0);
                direct.push((row.get(1), format!("{ty}/{id}")));
            }
        }
        direct.sort_by_key(|(rank, _)| *rank);
        let direct: Vec<String> = direct.into_iter().map(|(_, object)| object).collect();
        let (by_words, by_meaning, understood) = self.records_in_index(call, asked, only, by_meaning)?;
        // A direct match counts for most, because someone who types an ID means that record.
        let found = fuse(&[(3.0, direct.clone()), (1.0, by_words.clone()), (1.0, by_meaning.clone())]);
        let more = found.len() > MOST_FOUND;
        let mut results = Vec::new();
        for object in found {
            if results.len() >= MOST_FOUND {
                break;
            }
            // Reading the record checks its clearance again, in case it changed since the index was built.
            let Some((ty, id)) = object.split_once('/') else { continue };
            let t = self.object_type(ty).expect("the index only holds stored types");
            let title = self.column(call, ty, "r", "title", &t.title, true)?;
            let select = Self::select_list(std::slice::from_ref(&title));
            let columns = if select.is_empty() { "1".to_string() } else { select.join(", ") };
            let rows = self.rows(&format!("SELECT {columns} FROM {} r WHERE r._id = $1 AND r._level <= $2", table(ty)), &[&id, &level])?;
            let Some(row) = rows.first() else { continue };
            let mut values = Self::read_columns(call, &object, std::slice::from_ref(&title), row, 0)?;
            let mut matched = Vec::new();
            if direct.contains(&object) {
                matched.push("exact or title");
            }
            if by_words.contains(&object) {
                matched.push("words");
            }
            if by_meaning.contains(&object) {
                matched.push("meaning");
            }
            call.records.push(object.clone());
            results.push(json!({ "object": object, "title": values.remove("title").unwrap_or(Value::Null), "matched": matched }));
        }
        let mut out = json!({ "results": results });
        if more {
            out["more"] = json!(true);
        }
        if !understood {
            out["searched_by_meaning"] = json!(false);
        }
        Ok(out)
    }

    /// How many records to give, and from which on. None at all gives only how many there are.
    pub(super) fn limits(args: &Value) -> Result<(i64, i64), Refusal> {
        let limit = args.get("limit").and_then(Value::as_i64).unwrap_or(DEFAULT_LIMIT).clamp(0, MOST_RECORDS);
        Ok((limit, offset(args)?))
    }
}
