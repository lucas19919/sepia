//! The model providers: connecting one, the models it has, and trying one before it's given a job.

use super::*;
use crate::actors::Actor;
use crate::engine::Engine;
use sepia_gateway::{hosts, keys, sealed};
use sepia_search::embed::Embedder;
use sepia_search::index::LONGEST_INDEXED;
use sepia_search::local;
use serde_json::{Value, json};

// Models

/// A model provider: its name, its API's address, the hosts its key may go to, and where it runs.
pub(super) struct Provider {
    pub(super) name: &'static str,
    base: &'static str,
    hosts: &'static [&'static str],
    runs: &'static str,
    pub(super) region: &'static str,
}

pub(super) fn provider(id: &str) -> Option<Provider> {
    let p = |name, base, hosts, runs, region| Some(Provider { name, base, hosts, runs, region });
    match id {
        "anthropic" => p("Anthropic", "https://api.anthropic.com/v1", &["api.anthropic.com"], "external", "Anthropic, United States"),
        "openai" => p("OpenAI", "https://api.openai.com/v1", &["api.openai.com"], "external", "OpenAI, United States"),
        "gemini" => p("Google Gemini", "https://generativelanguage.googleapis.com/v1beta/openai", &["generativelanguage.googleapis.com"], "external", "Google, United States"),
        "mistral" => p("Mistral", "https://api.mistral.ai/v1", &["api.mistral.ai"], "external", "Mistral, France"),
        "fireworks" => p("Fireworks AI", "https://api.fireworks.ai/inference/v1", &["api.fireworks.ai"], "external", "Fireworks AI, United States"),
        "together" => p("Together AI", "https://api.together.ai/v1", &["api.together.ai", "us-api.together.ai", "api.together.xyz"], "external", "Together AI, United States"),
        "groq" => p("Groq", "https://api.groq.com/openai/v1", &["api.groq.com"], "external", "Groq, United States"),
        "cerebras" => p("Cerebras", "https://api.cerebras.ai/v1", &["api.cerebras.ai"], "external", "Cerebras, United States"),
        "openrouter" => p("OpenRouter", "https://openrouter.ai/api/v1", &["openrouter.ai"], "external", "OpenRouter, which passes it on to whoever runs the model"),
        "deepinfra" => p("DeepInfra", "https://api.deepinfra.com/v1/openai", &["api.deepinfra.com"], "external", "DeepInfra, United States"),
        "nebius" => p("Nebius", "https://api.tokenfactory.nebius.com/v1", &["api.tokenfactory.nebius.com"], "external", "Nebius, Netherlands"),
        "huggingface" => p("Hugging Face", "https://router.huggingface.co/v1", &["router.huggingface.co"], "external", "Hugging Face, which passes it on to whoever runs the model"),
        "azure" => p("Azure OpenAI", "", &[], "external", "Your Azure tenant"),
        "ollama" => p("Ollama", "http://localhost:11434/v1", &[], "inside", "This machine"),
        "other" => p("Any other API", "", &[], "external", "Where its address points"),
        _ => None,
    }
}

/// Whether a provider shows its list of models to anybody, so a list that came back doesn't mean the key works. One of
/// these answers with the model first, before it's added.
fn lists_to_anyone(id: &str) -> bool {
    matches!(id, "openrouter" | "huggingface" | "deepinfra")
}

/// The address a provider's models are called at, from what was given.
fn model_base(id: &str, fields: &Value) -> Result<String, Value> {
    let p = provider(id).ok_or_else(|| no("bad_setup", "That isn't a provider Sepia knows.", "Pick one of the tiles under Add a model."))?;
    let given = |name: &str| fields[name].as_str().map(str::trim).filter(|v| !v.is_empty()).map(|v| v.trim_end_matches('/').to_string());
    match id {
        "azure" => {
            let endpoint = given("endpoint").ok_or_else(|| no("missing_field", "Give the endpoint.", "It's in the Azure portal: your OpenAI resource, Keys and Endpoint."))?;
            let host = hosts::parse(&endpoint).filter(|a| a.https).map(|a| a.host).unwrap_or_default();
            let local = hosts::local_allowed() && hosts::is_local(&host);
            if !(host.ends_with(".openai.azure.com") || host.ends_with(".cognitiveservices.azure.com") || local) {
                return Err(no("not_its_host", "That isn't an Azure OpenAI endpoint.", "It ends in .openai.azure.com: copy it from Keys and Endpoint."));
            }
            Ok(if endpoint.ends_with("/v1") { endpoint } else { format!("{}/openai/v1", endpoint.trim_end_matches("/openai")) })
        }
        "ollama" => Ok(given("address").map(|a| if a.ends_with("/v1") { a } else { format!("{a}/v1") }).unwrap_or_else(|| p.base.to_string())),
        "other" => given("address").ok_or_else(|| no("missing_field", "Give its address.", "It's where the API answers, such as https://models.acme.example/v1.")),
        _ => match given("api_url") {
            Some(url) if hosts::allowed(&url, p.hosts) => Ok(url),
            Some(_) => Err(no("not_its_host", "That isn't the provider's own address.", "Leave the address out, so Sepia uses the provider's own.")),
            None => Ok(p.base.to_string()),
        },
    }
}

/// The provider an address belongs to: one given as any other API is still Google's or OpenAI's when that's its host.
pub(super) fn whose<'i>(id: &'i str, base: &str) -> &'i str {
    if id != "other" {
        return id;
    }
    let host = hosts::parse(base).map(|a| a.host).unwrap_or_default();
    ids(Kind::Model).find(|i| provider(i).is_some_and(|p| p.hosts.contains(&host.as_str()))).unwrap_or(id)
}

/// The provider one of the models kept is from, as it was added or by its address.
pub(crate) fn provider_of(engine: &mut Engine<'_>, name: &str, url: &str) -> String {
    let given = engine.client.query_opt("SELECT value->>'provider' FROM sepia.settings WHERE key = 'model:' || $1", &[&name]).ok().flatten().and_then(|r| r.get::<_, Option<String>>(0));
    whose(given.as_deref().unwrap_or("other"), url).to_string()
}

/// Who a person knows a provider as: its name, OpenCode for its address, or the host of any other API's.
pub(super) fn known_as(id: &str, base: &str) -> String {
    let host = hosts::parse(base).map(|a| a.host).unwrap_or_default();
    match whose(id, base) {
        "other" if host == "opencode.ai" => "OpenCode".to_string(),
        "other" if !host.is_empty() => host,
        id => provider(id).map(|p| p.name).unwrap_or("The provider").to_string(),
    }
}

/// Where a provider's models are, and the key that goes with them.
pub(super) struct Access {
    pub(super) base: String,
    pub(super) key: Option<String>,
    /// The variable the key is set in where Sepia runs, when it came from there: another model of the provider's then
    /// reads the same one, and nothing is sealed.
    pub(super) set_in: Option<String>,
}

/// A provider that's connected already, by the name of one of its models: its address and its key, which opens only
/// for the address it was given for, so it never goes anywhere else.
fn connected(engine: &mut Engine<'_>, name: &str) -> Result<Access, Value> {
    let levels = engine.compiled.ontology.levels.clone();
    let gone = || no("not_found", "That provider isn't connected any more.", "Connect it again under Add a provider.");
    let endpoint = sepia_gateway::load(&mut engine.client, &levels, name).map_err(|_| gone())?.ok_or_else(gone)?;
    let set_in = endpoint.key_env.clone().filter(|slot| keys::value(slot).is_some());
    let key = set_in.as_deref().and_then(keys::value).or_else(|| endpoint.sealed_key.as_ref().map(|k| k.0.clone()));
    if endpoint.key_env.is_some() && key.is_none() {
        return Err(no("no_key", "Its key is missing.", "Give it a new key."));
    }
    Ok(Access { base: endpoint.url, key, set_in })
}

/// Where a provider's models are, and the key that goes with them, checked before anything is sent: as pasted, or with
/// `from`, those of a provider that's connected already.
fn model_access(engine: &mut Engine<'_>, id: &str, fields: &Value) -> Result<Access, Value> {
    if let Some(name) = fields["from"].as_str() {
        return connected(engine, name);
    }
    let base = model_base(id, fields)?;
    let key = typed(fields, "key", "Key")?.map(str::to_string);
    let needs_key = !matches!(id, "ollama" | "other");
    if needs_key && key.is_none() {
        return Err(no("missing_field", "Paste the key.", "Make one in the provider's console, for Sepia alone, so it's easy to stop later."));
    }
    let local = hosts::parse(&base).is_some_and(|a| hosts::is_local(&a.host));
    if !base.starts_with("https://") && !local {
        return Err(no("needs_https", "A key only goes over https.", "Give the address starting https://, unless the model runs on this machine."));
    }
    Ok(Access { base, key, set_in: None })
}

/// The jobs a model can be given as it's added: answers and agents, drafting the firm's model, search, and reranking
/// what search finds. The one for answers is every agent's too, until agents are given another.
const JOBS: [&str; 4] = ["copilot", "modelling", "embeddings", "reranking"];

fn bad_job() -> Value {
    no("bad_job", "That isn't a job a model can be given here.", "Use copilot, modelling, embeddings or reranking.")
}

/// The models Sepia suggests for each job, by provider (or, for any other API, its host), best first: answers and
/// agents, drafting, then search. One is only suggested when the provider lists it, so a list that's out of date
/// suggests nothing rather than a model that isn't there.
const SUGGESTED: [(&str, [&[&str]; 3]); 7] = [
    ("anthropic", [&["claude-sonnet-5-5", "claude-sonnet-4-5", "claude-sonnet-4"], &["claude-opus-5-5", "claude-opus-4-5", "claude-opus-4-1", "claude-sonnet-4-5"], &[]]),
    ("openai", [&["gpt-5.2", "gpt-5.1", "gpt-5", "gpt-4.1"], &["gpt-5.2", "gpt-5.1", "gpt-5", "gpt-4.1"], &["text-embedding-3-small", "text-embedding-3-large"]]),
    ("gemini", [&["gemini-3-pro-preview", "gemini-2.5-pro", "gemini-2.5-flash"], &["gemini-3-pro-preview", "gemini-2.5-pro"], &["gemini-embedding-001", "text-embedding-004"]]),
    ("mistral", [&["mistral-medium-latest", "mistral-large-latest"], &["mistral-large-latest", "mistral-medium-latest"], &["mistral-embed"]]),
    ("fireworks", [&["accounts/fireworks/models/kimi-k3", "accounts/fireworks/models/glm-5p3-flash"], &["accounts/fireworks/models/kimi-k3", "accounts/fireworks/models/glm-5p3-flash"], &["fireworks/qwen3-embedding-8b", "accounts/fireworks/models/qwen3-embedding-8b"]]),
    ("ollama", [&["qwen3", "gpt-oss", "llama3.3", "mistral-small"], &["qwen3", "gpt-oss", "llama3.3"], &["nomic-embed-text", "mxbai-embed-large", "bge-m3"]]),
    ("opencode.ai", [&["kimi-k2.5", "kimi-k2", "glm-4.7", "claude-sonnet-4-5"], &["glm-4.7", "glm-4.6", "kimi-k2.5", "claude-opus-4-5"], &[]]),
];

/// Whether a listed model is the one named: the same, or it with a date (`-20250929`, `-2025-04-14`) or a tag (`:8b`).
pub(super) fn is_named(listed: &str, name: &str) -> bool {
    let Some(rest) = listed.strip_prefix(name) else { return false };
    rest.is_empty() || rest.starts_with(':') || rest.strip_prefix('-').is_some_and(|r| r.len() >= 4 && r.starts_with("20") && r[..4].bytes().all(|b| b.is_ascii_digit()))
}

/// Whether a model says how well a text answers a question, by its name.
pub(super) fn reranks(model: &str) -> bool {
    model.to_lowercase().contains("rerank")
}

/// Whether a model turns text into vectors, by its name.
pub(super) fn embeds(model: &str) -> bool {
    let m = model.to_lowercase();
    // Some list a model under who made it, as in `baai/bge-m3`.
    let own = m.rsplit('/').next().unwrap_or(&m);
    !reranks(&m) && (m.contains("embed") || ["bge-", "all-minilm", "gte-", "e5-"].iter().any(|w| own.starts_with(w)) || own.contains("-e5-"))
}

/// Whether a model can't hold a conversation, by its name: speech, images, moderation, vectors, or reranking.
pub(super) fn cant_chat(model: &str) -> bool {
    let m = model.to_lowercase();
    embeds(&m) || reranks(&m) || ["tts", "whisper", "dall-e", "moderation", "transcribe", "realtime", "audio", "image", "davinci", "babbage", "sora", "flux", "stable-diffusion"].iter().any(|w| m.contains(w))
}

/// The model Sepia suggests for each job from those listed, where it knows one.
pub(super) fn suggested(id: &str, base: &str, chat: &[String], vectors: &[String]) -> Value {
    let host = hosts::parse(base).map(|a| a.host).unwrap_or_default();
    let id = whose(id, base);
    let key = if id == "other" { host.as_str() } else { id };
    let Some((_, lists)) = SUGGESTED.iter().find(|(k, _)| *k == key) else { return json!({}) };
    let mut found = serde_json::Map::new();
    for (job, names) in JOBS.iter().zip(lists) {
        let listed = if *job == "embeddings" { vectors } else { chat };
        if let Some(model) = names.iter().find_map(|n| listed.iter().find(|l| is_named(l, n))) {
            found.insert(job.to_string(), json!(model));
        }
    }
    Value::Object(found)
}

pub(super) fn check_model(engine: &mut Engine<'_>, id: &str, fields: &Value) -> Result<Value, Value> {
    let access = model_access(engine, id, fields)?;
    list_models(id, &access)
}

/// Asks a provider which models its key may use.
fn list_models(id: &str, access: &Access) -> Result<Value, Value> {
    let (base, key) = (&access.base, &access.key);
    let who = known_as(id, base);
    let region = provider(whose(id, base)).map(|p| p.region).unwrap_or("Where its address points");
    let mut headers = Vec::new();
    if let Some(key) = key {
        headers.push(("Authorization", format!("Bearer {key}")));
        headers.extend(sepia_gateway::provider_headers(base, key));
    }
    // Cohere lists twenty at a time unless it's asked for more.
    let all = if hosts::parse(base).is_some_and(|a| a.host == "api.cohere.com") { "?page_size=1000" } else { "" };
    let listed = call("GET", &format!("{base}/models{all}"), &headers, None, &who)?;
    // What the provider said goes behind Details, the key taken out of it.
    let said = || sepia_gateway::scrub(&format!("{} {}", listed.status, listed.text.trim()), key.as_deref());
    if listed.status == 401 || listed.status == 403 {
        let console = if id == "other" && who != "OpenCode" { "where it was made".to_string() } else { format!("{who}'s console") };
        let mut refused = no("refused", "The key was refused.", format!("Copy it again from {console}."));
        refused["said"] = json!(said());
        return Err(refused);
    }
    // Some have no list, such as a server that only reranks. Its model is typed, and tried as it's added.
    if id == "other" && [404, 405, 501].contains(&listed.status) {
        return Ok(json!({ "line": "It has no list of models", "unlisted": true, "models": [], "chat": [], "vectors": [], "rerankers": [], "suggested": {}, "runs": region, "url": base }));
    }
    if !listed.ok() {
        let mut refused = no("refused", format!("{who} didn't list its models."), "Check the address, then try again.");
        refused["said"] = json!(said());
        return Err(refused);
    }
    // Under `data` or `models`, or as Together gives it, the list by itself.
    let models: Vec<String> = listed.body["data"].as_array().or(listed.body["models"].as_array()).or(listed.body.as_array()).into_iter().flatten().filter_map(|m| m["id"].as_str().or(m["name"].as_str()).map(str::to_string)).take(MOST_MODELS).collect();
    if models.is_empty() {
        return Err(no("no_models", format!("{who} lists no models for that key."), "Check the key may use models, or that a model is deployed."));
    }
    let line = if key.is_some() && !lists_to_anyone(whose(id, base)) { format!("Key works · {} models", models.len()) } else { format!("Found {} models", models.len()) };
    let chat: Vec<String> = models.iter().filter(|m| !cant_chat(m)).cloned().collect();
    let vectors: Vec<String> = models.iter().filter(|m| embeds(m)).cloned().collect();
    let rerankers: Vec<String> = models.iter().filter(|m| reranks(m)).cloned().collect();
    let suggested = suggested(id, base, &chat, &vectors);
    Ok(json!({ "line": line, "models": models, "chat": chat, "vectors": vectors, "rerankers": rerankers, "suggested": suggested, "runs": region, "url": base }))
}

/// What a provider's model does, which is what it's tried with and which jobs it's offered for.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Chat,
    Search,
    Rerank,
}

impl Does {
    /// As somebody said, by the jobs it's given, or by its name.
    fn of(model: &str, said: &Value, jobs: &[&str]) -> Self {
        match said.as_str() {
            Some("chat") => Does::Chat,
            Some("search") => Does::Search,
            Some("rerank") => Does::Rerank,
            _ if jobs.contains(&"embeddings") => Does::Search,
            _ if jobs.contains(&"reranking") || reranks(model) => Does::Rerank,
            _ if embeds(model) => Does::Search,
            _ => Does::Chat,
        }
    }

    fn said(self) -> &'static str {
        match self {
            Does::Chat => "chat",
            Does::Search => "search",
            Does::Rerank => "rerank",
        }
    }
}

/// How long a model's vectors are asked to be, when what it gives by itself is longer than the index takes.
const SHORTER: i32 = 1536;

/// Tries a model for search with a few titles of Sepia's own, and measures how close a match has to be with it. One
/// whose vectors are longer than the index takes is asked for shorter ones. Gives the lengths it's asked for and gave.
fn try_search(engine: &mut Engine<'_>, endpoint: &mut sepia_gateway::Endpoint) -> sepia_gateway::Tried {
    let mut tried = sepia_gateway::try_embed(&mut engine.client, endpoint);
    if tried.length.is_some_and(|l| l > LONGEST_INDEXED) {
        endpoint.dimensions = Some(SHORTER);
        tried = sepia_gateway::try_embed(&mut engine.client, endpoint);
    }
    let too_long = |length: usize| format!("Its vectors are {length} long, and Sepia's search takes at most {LONGEST_INDEXED}.");
    if let (None, Some(length)) = (&tried.failed, tried.length)
        && length > LONGEST_INDEXED
    {
        tried.failed = Some(too_long(length));
        tried.outcome = "refused".to_string();
    }
    if tried.failed.is_none() {
        let (scale, exchanges) = sepia_search::scale::measure(&Embedder::Hosted(endpoint.clone()));
        for exchange in exchanges {
            let _ = sepia_gateway::log(&mut engine.client, &sepia_gateway::test_purpose(), &exchange);
        }
        endpoint.closest_distance = scale.ok().map(|s| s.closest);
    }
    tried
}

/// Tries a model with what it does, holding nothing of the firm's.
fn try_it(engine: &mut Engine<'_>, does: Does, endpoint: &mut sepia_gateway::Endpoint) -> sepia_gateway::Tried {
    match does {
        Does::Chat => sepia_gateway::try_chat(&mut engine.client, endpoint),
        Does::Search => try_search(engine, endpoint),
        Does::Rerank => sepia_gateway::try_rerank(&mut engine.client, endpoint),
    }
}

/// A provider's model as it's tried before anything of it is kept.
fn candidate(id: &str, access: &Access, model: &str, name: &str) -> sepia_gateway::Endpoint {
    let local = hosts::parse(&access.base).is_some_and(|a| hosts::is_local(&a.host));
    sepia_gateway::Endpoint {
        key_env: access.key.as_ref().map(|_| access.set_in.clone().unwrap_or_else(|| sepia_gateway::model_slot(name))),
        sealed_key: access.key.clone().map(keys::Opened),
        name: name.to_string(),
        url: access.base.clone(),
        model: model.to_string(),
        runs: if local { "inside" } else { provider(id).map(|p| p.runs).unwrap_or("external") }.to_string(),
        // Nothing of the firm's is sent, so the lowest level is enough.
        highest_level: 0,
        compartments: Vec::new(),
        trained_level: None,
        trained_compartments: Vec::new(),
        dimensions: None,
        closest_distance: None,
    }
}

/// Tries one model for one job with a tiny request that holds nothing of the firm's, before anything is kept. The key
/// as pasted, or as its variable has it, goes only to the provider's own address. Says how long it took to answer, or
/// in plain words why it didn't, with what the provider said, the key taken out, for Details.
pub(super) fn try_model(engine: &mut Engine<'_>, id: &str, body: &Value) -> Result<Value, Value> {
    let access = model_access(engine, id, &body["fields"])?;
    let model = typed(&body["choices"], "model", "The model")?.ok_or_else(|| no("missing_field", "Pick a model.", "Choose one from the list."))?.to_string();
    let job = body["choices"]["job"].as_str().unwrap_or("copilot");
    if !JOBS.contains(&job) {
        return Err(bad_job());
    }
    let mut endpoint = candidate(id, &access, &model, &endpoint_name(&model));
    let does = match job {
        "embeddings" => Does::Search,
        "reranking" => Does::Rerank,
        _ => Does::Chat,
    };
    let tried = try_it(engine, does, &mut endpoint);
    let seconds = (f64::from(tried.millis) / 100.0).round() / 10.0;
    Ok(match tried.failed {
        None => json!({ "works": true, "seconds": seconds }),
        Some(_) => json!({ "works": false, "why": plainly(&known_as(id, &access.base), &tried), "said": tried.said }),
    })
}

/// Why a model didn't answer, in plain words, from what its provider said: the key refused, a plan that doesn't
/// allow it, no credit, no such model, too busy, or not reached. Anything else gets a general line.
fn plainly(who: &str, tried: &sepia_gateway::Tried) -> String {
    let said = tried.said.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| said.contains(w));
    let status = tried.status.unwrap_or(0);
    match tried.outcome.as_str() {
        // Sepia's own words already, such as a key that may only go over https.
        "no_key" | "refused" => return tried.failed.clone().unwrap_or_default(),
        "gave_up" if tried.status.is_none() => return format!("{who} can't be reached from Sepia's server."),
        "bad_reply" => return format!("{who} answered, but not as this job needs."),
        _ => {}
    }
    if status == 401 || says(&["invalid api key", "invalid_api_key", "incorrect api key", "invalid x-api-key", "authentication"]) {
        format!("{who} refused the key for this model.")
    } else if says(&["coding agent", "coding tool"]) {
        format!("{who} only lets coding tools use this plan.")
    } else if status == 402 || says(&["insufficient_quota", "credit", "balance", "billing"]) {
        format!("The {who} account has no credit left.")
    } else if status == 404 || says(&["model_not_found", "does not exist", "no such model", "unknown model", "not found"]) {
        format!("{who} has no model by that name.")
    } else if status == 403 || says(&["not allowed", "not available", "permission", "plan", "tier", "subscription", "upgrade"]) {
        format!("Your {who} plan doesn't include this model.")
    } else if status == 429 || says(&["rate limit", "rate_limit", "overloaded"]) {
        format!("{who} is busy right now.")
    } else {
        format!("{who} didn't answer.")
    }
}

/// An endpoint's name from its model's: lower case, with anything but letters and digits as a dash. Google lists its
/// models as `models/gemini-…`, and Fireworks as `accounts/fireworks/models/…`, which says nothing.
pub(super) fn endpoint_name(model: &str) -> String {
    let mut name: String = model.trim_start_matches("accounts/fireworks/").trim_start_matches("models/").to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    while name.contains("--") {
        name = name.replace("--", "-");
    }
    let name = name.trim_matches('-').chars().take(60).collect::<String>();
    if name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) { name } else { format!("m-{name}") }
}

/// The name a model is kept under: its own, unless another provider's model has it already, which then keeps it.
fn free_name(engine: &mut Engine<'_>, name: &str, url: &str) -> Result<String, Value> {
    let taken = |engine: &mut Engine<'_>, name: &str| {
        let row = engine.client.query_opt("SELECT url FROM sepia.ai_endpoints WHERE name = $1", &[&name]).map_err(|_| no("failed", "The model couldn't be added.", "Try again in a minute."))?;
        Ok::<bool, Value>(row.is_some_and(|r| r.get::<_, String>(0) != url.trim_end_matches('/')))
    };
    let mut free = name.to_string();
    let mut n = 2;
    while taken(engine, &free)? {
        free = format!("{name}-{n}");
        n += 1;
    }
    Ok(free)
}

pub(super) fn add_model(engine: &mut Engine<'_>, actor: &Actor, id: &str, body: &Value) -> Result<Value, Value> {
    let fields = &body["fields"];
    let access = model_access(engine, id, fields)?;
    let found = list_models(id, &access)?;
    let model = body["choices"]["model"].as_str().unwrap_or_default().trim().to_string();
    if model.is_empty() {
        return Err(no("missing_field", "Pick a model.", "Choose one from the list, or type its name."));
    }
    let unlisted = found["unlisted"] == true;
    if !unlisted && !found["models"].as_array().is_some_and(|m| m.iter().any(|x| x == &json!(model))) {
        return Err(no("bad_model", "Choose one of the models the provider listed.", "Pick it from Model."));
    }
    let ceiling = ceiling_of(engine, &body["choices"])?;
    // The jobs it's given, if any are named, as setup does: each is checked before anything is kept.
    let jobs: Option<Vec<&str>> = body["choices"]["jobs"].as_array().map(|j| j.iter().filter_map(Value::as_str).collect());
    if jobs.as_ref().is_some_and(|j| j.iter().any(|job| !JOBS.contains(job))) {
        return Err(bad_job());
    }
    let does = Does::of(&model, &body["choices"]["does"], jobs.as_deref().unwrap_or_default());
    let name = free_name(engine, &endpoint_name(&model), &access.base)?;
    // One for search is measured, one that reranks has to put the right one of two first, and one no list names, or
    // whose list doesn't show that the key works, has to answer at all.
    let mut tried_as = candidate(id, &access, &model, &name);
    if does != Does::Chat || unlisted || lists_to_anyone(whose(id, &access.base)) {
        let tried = try_it(engine, does, &mut tried_as);
        if tried.failed.is_some() {
            let mut refused = no("refused", plainly(&known_as(id, &access.base), &tried), "Check the model's name and what it does, then add it again.");
            refused["said"] = json!(tried.said);
            return Err(refused);
        }
    }
    let url = access.base;
    let key = access.key.as_deref().filter(|_| access.set_in.is_none());
    let slot = access.set_in.clone().unwrap_or_else(|| sepia_gateway::model_slot(&name));
    if key.is_some() && keys::value(&slot).is_none() && sealed::Key::from_env().is_err() {
        return Err(no("no_secrets_key", sealed::NoKey::NotSet.message(), sealed::HOW_TO_SET));
    }
    let levels = engine.compiled.ontology.levels.clone();
    let compartments: Vec<String> = ceiling.compartments.iter().cloned().collect();
    let new = sepia_gateway::NewEndpoint {
        name: &name,
        url: &url,
        model: &model,
        runs: &tried_as.runs,
        highest_level: &levels[ceiling.level.min(levels.len().saturating_sub(1))],
        compartments: &compartments,
        key_env: access.key.as_ref().map(|_| slot.as_str()),
        dimensions: tried_as.dimensions,
        closest_distance: tried_as.closest_distance,
    };
    sepia_gateway::add(&mut engine.client, &levels, &new).map_err(|why| no("refused", why, "Check the address, then add it again."))?;
    if let Some(key) = key {
        seal_given(engine, actor, &[(slot.as_str(), Some(key))], &sepia_gateway::model_use(&name, &url))?;
    }
    match &jobs {
        Some(jobs) => {
            for job in jobs {
                sepia_gateway::assign(&mut engine.client, job, &name).map_err(|why| no("refused", why, "Add it again."))?;
                if *job == "copilot" {
                    for_agents(engine, &name);
                }
            }
        }
        // Otherwise the first model answers the copilot, so asking works as soon as one's added.
        None if does != Does::Chat || cant_chat(&model) => {}
        None => {
            let copilot = engine.client.query_opt("SELECT 1 FROM sepia.ai_jobs WHERE job = 'copilot'", &[]).ok().flatten().is_some();
            if !copilot {
                let _ = sepia_gateway::assign(&mut engine.client, "copilot", &name);
                for_agents(engine, &name);
            }
        }
    }
    engine.client.execute("INSERT INTO sepia.settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value", &[&format!("model:{name}"), &json!({ "provider": id, "does": does.said() })]).ok();
    Ok(json!({ "added": name, "model": model }))
}

/// Gives agents the model that answers, when they have none yet, so a new agent works without choosing one.
fn for_agents(engine: &mut Engine<'_>, name: &str) {
    let set = engine.client.query_opt("SELECT 1 FROM sepia.ai_jobs WHERE job = $1", &[&sepia_gateway::AGENTS]).ok().flatten().is_some();
    if !set {
        let _ = sepia_gateway::assign(&mut engine.client, sepia_gateway::AGENTS, name);
    }
}

/// The models of the provider `name` is one of: those called at the same address.
fn siblings(engine: &mut Engine<'_>, name: &str) -> Result<Vec<String>, Value> {
    let rows = engine
        .client
        .query("SELECT name FROM sepia.ai_endpoints WHERE url = (SELECT url FROM sepia.ai_endpoints WHERE name = $1) ORDER BY name", &[&name])
        .map_err(|_| no("failed", "The provider couldn't be read.", "Try again in a minute."))?;
    if rows.is_empty() {
        return Err(no("not_found", "That provider isn't connected any more.", "Connect it again under Add a provider."));
    }
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// Gives a connected provider a new key, checked with it first, sealed for each of its models.
pub(super) fn replace_key(engine: &mut Engine<'_>, actor: &Actor, name: &str, fields: &Value) -> Result<Value, Value> {
    let models = siblings(engine, name)?;
    let failed = |_| no("failed", "The key couldn't be kept.", "Try again in a minute.");
    let key = typed(fields, "key", "Key")?.ok_or_else(|| no("missing_field", "Paste the key.", "Make one in the provider's console, for Sepia alone, so it's easy to stop later."))?;
    let row = engine.client.query_one("SELECT e.url, s.value->>'provider' FROM sepia.ai_endpoints e LEFT JOIN sepia.settings s ON s.key = 'model:' || e.name WHERE e.name = $1", &[&name]).map_err(failed)?;
    let (url, id): (String, Option<String>) = (row.get(0), row.get(1));
    let in_place: Vec<Option<String>> = engine.client.query("SELECT key_env FROM sepia.ai_endpoints WHERE name = ANY($1)", &[&models]).map_err(failed)?.iter().map(|r| r.get(0)).collect();
    if in_place.iter().flatten().any(|slot| keys::value(slot).is_some()) {
        return Err(no("set_where_it_runs", "Its key is set where Sepia runs, which wins over one given here.", "Change it there, then restart Sepia."));
    }
    if let Err(why) = sealed::Key::from_env() {
        return Err(no("no_secrets_key", why.message(), sealed::HOW_TO_SET));
    }
    sepia_gateway::check_url(&url, "external", true).map_err(|why| no("needs_https", why, "Connect the provider again at an https address."))?;
    let found = list_models(id.as_deref().unwrap_or("other"), &Access { base: url.clone(), key: Some(key.to_string()), set_in: None })?;
    for model in &models {
        let slot = sepia_gateway::model_slot(model);
        seal_given(engine, actor, &[(slot.as_str(), Some(key))], &sepia_gateway::model_use(model, &url))?;
        engine.client.execute("UPDATE sepia.ai_endpoints SET key_env = $2 WHERE name = $1", &[model, &slot]).map_err(failed)?;
    }
    Ok(json!({ "replaced": models, "line": found["line"] }))
}

/// Disconnects a provider: each of its models goes, and so do the keys sealed for them.
pub(super) fn disconnect(engine: &mut Engine<'_>, actor: &Actor, name: &str) -> Result<Value, Value> {
    let models = siblings(engine, name)?;
    for model in &models {
        remove_model(engine, actor, model)?;
    }
    Ok(json!({ "disconnected": models }))
}

pub(super) fn remove_model(engine: &mut Engine<'_>, actor: &Actor, name: &str) -> Result<Value, Value> {
    let failed = |_| no("failed", "The model couldn't be removed.", "Try again in a minute.");
    let found = engine.client.query_opt("SELECT key_env FROM sepia.ai_endpoints WHERE name = $1", &[&name]).map_err(failed)?;
    let Some(row) = found else { return Err(no("not_found", "There's no such model.", "It may have been removed already.")) };
    let slot: Option<String> = row.get(0);
    // An agent it worked for goes on with the default, if there is one, so what it earned with this one ends.
    crate::agents::end_rooms_on(&mut engine.client, name, &actor.id).map_err(failed)?;
    engine.client.execute("DELETE FROM sepia.ai_jobs WHERE endpoint = $1", &[&name]).map_err(failed)?;
    engine.client.execute("DELETE FROM sepia.endpoint_prices WHERE endpoint = $1", &[&name]).map_err(failed)?;
    engine.client.execute("DELETE FROM sepia.ai_endpoints WHERE name = $1", &[&name]).map_err(failed)?;
    engine.client.execute("DELETE FROM sepia.settings WHERE key = $1", &[&format!("model:{name}")]).map_err(failed)?;
    if let Some(slot) = slot.filter(|s| *s == sepia_gateway::model_slot(name)) {
        keys::forget(&mut engine.client, &[&slot]).map_err(|why| no("failed", why, "Try again in a minute."))?;
    }
    Ok(json!({ "removed": name }))
}

/// The models Sepia runs itself, for search, reranking and scans: each, whether its files are there, which are in use
/// where no provider's model has the job, and whether somebody chose them.
pub(super) fn on_this_machine(engine: &mut Engine<'_>) -> Value {
    let models: Vec<Value> = local::all().iter().map(|m| json!({ "name": m.name, "job": m.does.job(), "there": m.there })).collect();
    let Ok(chosen) = local::chosen(&mut engine.client) else { return json!({ "models": models }) };
    let uses = |does: local::Does| json!({ "model": chosen.local(does).map(|m| m.name), "chosen": chosen.by_somebody(does) });
    json!({ "models": models, "embeddings": uses(local::Does::Search), "reranking": uses(local::Does::Rerank), "scans": uses(local::Does::Scans), "reads": chosen.reads() })
}
