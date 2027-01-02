//! The one way out to a model. A firm sets up OpenAI-compatible endpoints, each with the highest level it may receive,
//! and each job gets one. Every call goes on the record, whatever became of it. Only variables named `SEPIA_KEY_*` are
//! ever read as a key (`keys`), so no other setting where Sepia runs can be sent to an endpoint.

pub mod hosts;
pub mod keys;
pub mod links;
pub mod sealed;
pub mod website;

use postgres::GenericClient;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

const ATTEMPTS: u32 = 3;
const TIMEOUT: Duration = Duration::from_secs(180);
const TEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Somebody waits on a search, and what was found is there without this, so it's asked once and not waited on for long.
const RERANK_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq)]
pub struct Endpoint {
    pub name: String,
    pub url: String,
    pub model: String,
    /// `inside` the firm, or `external`.
    pub runs: String,
    /// The highest level it may receive, as an index into the model's levels.
    pub highest_level: usize,
    /// The compartments it may receive. None by default, so a compartment's values go only to an endpoint named for it.
    pub compartments: Vec<String>,
    /// The highest clearance level of data this model was fine-tuned on (None for base / untuned models).
    /// An actor below this level or lacking any trained compartment cannot call this endpoint.
    pub trained_level: Option<usize>,
    /// Compartments included in this endpoint's training set (empty for base / untuned models).
    pub trained_compartments: Vec<String>,
    pub key_env: Option<String>,
    /// Its key, pasted in Settings and opened from its seal as it was loaded, when no variable named `key_env` is set.
    /// It never prints.
    pub sealed_key: Option<keys::Opened>,
    /// Asks an embedding model for vectors this long, where it can shorten them.
    pub dimensions: Option<i32>,
    /// How close a match by meaning has to be, because each embedding model has its own scale.
    pub closest_distance: Option<f64>,
}

/// What a call was for and who it was for, to go on the record with it.
#[derive(Debug, Clone, Default)]
pub struct Purpose {
    pub job: String,
    pub actor_id: Option<String>,
    pub session_id: Option<i64>,
    pub level_cap: Option<i32>,
}

/// What happened on the wire. It holds sizes and a hash, not the content, which the session keeps if it should.
#[derive(Debug, Clone, Default)]
pub struct Exchange {
    pub endpoint: String,
    pub model: String,
    pub runs: String,
    pub request_sha256: String,
    pub request_bytes: i32,
    pub reply_bytes: i32,
    pub prompt_tokens: Option<i32>,
    pub completion_tokens: Option<i32>,
    pub items: i32,
    pub attempts: i32,
    pub millis: i32,
    pub outcome: String,
    /// The status the endpoint last answered with, or none if it was never reached.
    pub status: Option<u16>,
    /// What it last said when it failed, with the key taken out. Only a test keeps it: anything else may repeat what
    /// was sent. It never goes on the record.
    pub said: String,
}

pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

pub struct Reply {
    /// The model's turn as it should go back in the conversation.
    pub message: Value,
    pub content: Option<String>,
    pub tool_calls: Vec<ToolCall>,
}

fn level_index(levels: &[String], level: &str) -> Result<usize, String> {
    levels.iter().position(|l| l == level).ok_or_else(|| format!("`{level}` isn't a level. The levels are {}.", levels.join(", ")))
}

/// A key only goes over TLS, except to this machine. A firm's own server can use plain HTTP if it takes no key. A
/// cloud's metadata service, a link-local address, or a name that resolves to one, needs the operator's say-so where
/// Sepia runs, so a manager can't have Test read the machine's own credentials back. This machine and a firm's private
/// network are allowed, since a firm's own model server is usually there.
pub fn check_url(url: &str, runs: &str, has_key: bool) -> Result<(), String> {
    let allowed = hosts::local_allowed();
    check_url_with(url, runs, has_key, allowed)?;
    if let Some(address) = hosts::parse(url)
        && !allowed
        && hosts::resolves_off_limits(&address.host, address.port.unwrap_or(if address.https { 443 } else { 80 }))
    {
        return Err(off_limits(&address.host));
    }
    Ok(())
}

fn off_limits(host: &str) -> String {
    format!(
        "`{host}` is, or leads to, a link-local, metadata, multicast or unspecified address, and Sepia only sends there when {}=1 is set where it runs. Use the model server's own address.",
        hosts::ALLOW_LOCAL
    )
}

fn check_url_with(url: &str, runs: &str, has_key: bool, off_limits_allowed: bool) -> Result<(), String> {
    let Some(address) = hosts::parse(url) else {
        return Err("The address has to start with https://, and can't hold a name or a password.".to_string());
    };
    if hosts::is_off_limits(&address.host) && !off_limits_allowed {
        return Err(off_limits(&address.host));
    }
    if address.https || hosts::is_local(&address.host) {
        return Ok(());
    }
    if runs == "inside" && !has_key {
        return Ok(());
    }
    Err("A key only goes over https, and only a server inside the firm can use plain http.".to_string())
}

/// What a person fills in to add an endpoint.
pub struct NewEndpoint<'n> {
    pub name: &'n str,
    pub url: &'n str,
    pub model: &'n str,
    pub runs: &'n str,
    pub highest_level: &'n str,
    pub compartments: &'n [String],
    pub key_env: Option<&'n str>,
    pub dimensions: Option<i32>,
    pub closest_distance: Option<f64>,
}

pub fn add<C: GenericClient>(client: &mut C, levels: &[String], new: &NewEndpoint<'_>) -> Result<(), String> {
    level_index(levels, new.highest_level)?;
    if new.runs != "inside" && new.runs != "external" {
        return Err("Where it runs is either inside or external.".to_string());
    }
    if new.key_env.is_some_and(|k| !keys::may_read(k)) {
        return Err(keys::why_not("key_env", "SEPIA_KEY_MODEL"));
    }
    check_url(new.url, new.runs, new.key_env.is_some())?;
    let url = new.url.trim_end_matches('/');
    client
        .execute(
            "INSERT INTO sepia.ai_endpoints (name, url, model, runs, highest_level, key_env, dimensions, closest_distance, compartments) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (name) DO UPDATE SET url = $2, model = $3, runs = $4, highest_level = $5, key_env = $6, dimensions = $7, closest_distance = $8, compartments = $9",
            &[&new.name, &url, &new.model, &new.runs, &new.highest_level, &new.key_env, &new.dimensions, &new.closest_distance, &new.compartments],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Compartments as given, each one of the model's, sorted and once each.
pub fn checked_compartments(known: &[String], given: &[String]) -> Result<Vec<String>, String> {
    if let Some(unknown) = given.iter().find(|c| !known.contains(c)) {
        let known = if known.is_empty() { "none".to_string() } else { known.join(", ") };
        return Err(format!("`{unknown}` isn't a compartment. The model's compartments are {known}."));
    }
    let mut out = given.to_vec();
    out.sort();
    out.dedup();
    Ok(out)
}

/// Sets the compartments an endpoint may receive. Each has to be one of the model's, and none is the default.
pub fn set_compartments<C: GenericClient>(client: &mut C, known: &[String], endpoint: &str, compartments: &[String]) -> Result<(), String> {
    let given = checked_compartments(known, compartments)?;
    let changed = client.execute("UPDATE sepia.ai_endpoints SET compartments = $2 WHERE name = $1", &[&endpoint, &given]).map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err(format!("There's no endpoint called `{endpoint}`. Add it first."));
    }
    Ok(())
}

/// Sets the training clearance floor for a fine-tuned endpoint. Actors below this level or missing any trained
/// compartment are refused before calling the endpoint so memorised training data can never cross clearance lines.
pub fn set_trained_clearance<C: GenericClient>(
    client: &mut C,
    levels: &[String],
    known_compartments: &[String],
    endpoint: &str,
    trained_level: Option<&str>,
    trained_compartments: &[String],
) -> Result<(), String> {
    if let Some(level) = trained_level {
        level_index(levels, level)?;
    }
    let given_comps = checked_compartments(known_compartments, trained_compartments)?;
    let changed = client
        .execute(
            "UPDATE sepia.ai_endpoints SET trained_level = $2, trained_compartments = $3 WHERE name = $1",
            &[&endpoint, &trained_level, &given_comps],
        )
        .map_err(|e| e.to_string())?;
    if changed == 0 {
        return Err(format!("There's no endpoint called `{endpoint}`. Add it first."));
    }
    Ok(())
}

/// Gives a job an endpoint: `copilot`, `embeddings`, `reranking`, `modelling`, `agents` for every agent without its own, or
/// `agent:ID`.
pub fn assign<C: GenericClient>(client: &mut C, job: &str, endpoint: &str) -> Result<(), String> {
    let known = client.query_opt("SELECT 1 FROM sepia.ai_endpoints WHERE name = $1", &[&endpoint]).map_err(|e| e.to_string())?;
    if known.is_none() {
        return Err(format!("There's no endpoint called `{endpoint}`."));
    }
    client
        .execute("INSERT INTO sepia.ai_jobs (job, endpoint) VALUES ($1, $2) ON CONFLICT (job) DO UPDATE SET endpoint = $2", &[&job, &endpoint])
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Takes a job back to its default: for embeddings and reranking, a model on this machine.
pub fn unassign<C: GenericClient>(client: &mut C, job: &str) -> Result<(), String> {
    client.execute("DELETE FROM sepia.ai_jobs WHERE job = $1", &[&job]).map_err(|e| e.to_string())?;
    Ok(())
}

const FIELDS: &str = "name, url, model, runs, highest_level, key_env, dimensions, closest_distance, compartments, trained_level, trained_compartments";

fn from_row(levels: &[String], row: &postgres::Row) -> Result<Endpoint, String> {
    let trained_raw: Option<String> = row.get(9);
    let trained_level = trained_raw.as_deref().map(|l| level_index(levels, l)).transpose()?;
    Ok(Endpoint {
        name: row.get(0),
        url: row.get(1),
        model: row.get(2),
        runs: row.get(3),
        // A level the model no longer has fails here, so nothing goes out on a limit nobody can read.
        highest_level: level_index(levels, row.get(4))?,
        compartments: row.get(8),
        trained_level,
        trained_compartments: row.get(10),
        key_env: row.get(5),
        sealed_key: None,
        dimensions: row.get(6),
        closest_distance: row.get(7),
    })
}

pub fn load<C: GenericClient>(client: &mut C, levels: &[String], name: &str) -> Result<Option<Endpoint>, String> {
    let row = client.query_opt(&format!("SELECT {FIELDS} FROM sepia.ai_endpoints WHERE name = $1"), &[&name]).map_err(|e| e.to_string())?;
    row.map(|r| from_row(levels, &r).map(|e| with_sealed_key(client, e))).transpose()
}

/// The slot a model's key is sealed in when it's pasted in Settings, named like the variable that wins over it.
pub fn model_slot(name: &str) -> String {
    let upper: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
    format!("{}MODEL_{upper}", keys::PREFIX)
}

/// The one use a model's sealed key opens for: its endpoint and the host it was given for. So a key given for one
/// model never goes to another, nor to its own endpoint once that's pointed at another host.
pub fn model_use(name: &str, url: &str) -> String {
    format!("model:{name}:{}", hosts::parse(url).map(|a| a.host).unwrap_or_default())
}

/// Opens the endpoint's sealed key, if its variable isn't set and one was pasted for it, at this address.
fn with_sealed_key<C: GenericClient>(client: &mut C, mut endpoint: Endpoint) -> Endpoint {
    if let Some(slot) = endpoint.key_env.as_deref()
        && keys::value(slot).is_none()
    {
        endpoint.sealed_key = keys::open_sealed(client, slot, &model_use(&endpoint.name, &endpoint.url)).map(keys::Opened);
    }
    endpoint
}

/// The job whose model an agent uses when it has none of its own.
pub const AGENTS: &str = "agents";

/// The endpoint a job is set to use, if it has one. An agent without its own uses the one set for agents.
pub fn for_job<C: GenericClient>(client: &mut C, levels: &[String], job: &str) -> Result<Option<Endpoint>, String> {
    let row = client
        .query_opt(&format!("SELECT {FIELDS} FROM sepia.ai_endpoints WHERE name = (SELECT endpoint FROM sepia.ai_jobs WHERE job = $1 OR (job = $2 AND $1 LIKE 'agent:%') ORDER BY (job = $1) DESC LIMIT 1)"), &[&job, &AGENTS])
        .map_err(|e| e.to_string())?;
    row.map(|r| from_row(levels, &r).map(|e| with_sealed_key(client, e))).transpose()
}

/// Every endpoint and what uses it, for a person to look at. A key is only named by its variable.
pub fn list<C: GenericClient>(client: &mut C) -> Result<Value, String> {
    let rows = client
        .query(
            "SELECT e.name, e.url, e.model, e.runs, e.highest_level, e.key_env, COALESCE((SELECT array_agg(j.job ORDER BY j.job) FROM sepia.ai_jobs j WHERE j.endpoint = e.name), '{}'), e.compartments, e.trained_level, e.trained_compartments,
                    COALESCE((SELECT s.value->>'does' FROM sepia.settings s WHERE s.key = 'model:' || e.name), CASE WHEN e.dimensions IS NOT NULL OR e.closest_distance IS NOT NULL THEN 'search' ELSE 'chat' END)
             FROM sepia.ai_endpoints e ORDER BY e.name",
            &[],
        )
        .map_err(|e| e.to_string())?;
    let endpoints: Vec<Value> = rows
        .iter()
        .map(|r| {
            let key_env: Option<String> = r.get(5);
            // A name Sepia may not read as a key counts as unset, and is never looked up.
            let key_is_set = key_env.as_deref().map(|name| keys::value(name).is_some() || keys::open_sealed(client, name, &model_use(&r.get::<_, String>(0), &r.get::<_, String>(1))).is_some());
            let key_allowed = key_env.as_deref().map(keys::may_read);
            json!({ "name": r.get::<_, String>(0), "url": r.get::<_, String>(1), "model": r.get::<_, String>(2), "runs": r.get::<_, String>(3), "highest_level": r.get::<_, String>(4), "compartments": r.get::<_, Vec<String>>(7), "trained_level": r.get::<_, Option<String>>(8), "trained_compartments": r.get::<_, Vec<String>>(9), "key_env": key_env, "key_is_set": key_is_set, "key_allowed": key_allowed, "jobs": r.get::<_, Vec<String>>(6), "does": r.get::<_, String>(10) })
        })
        .collect();
    Ok(json!({ "endpoints": endpoints }))
}

/// The headers a provider reads a key from besides `Authorization`, by its own host: Anthropic's `x-api-key` and
/// Azure OpenAI's `api-key`. Nothing for any other host.
pub fn provider_headers(url: &str, key: &str) -> Vec<(&'static str, String)> {
    let host = hosts::parse(url).map(|a| a.host).unwrap_or_default();
    if host == "api.anthropic.com" {
        vec![("x-api-key", key.to_string()), ("anthropic-version", "2023-06-01".to_string())]
    } else if host.ends_with(".openai.azure.com") || host.ends_with(".cognitiveservices.azure.com") {
        vec![("api-key", key.to_string())]
    } else {
        Vec::new()
    }
}

/// The headers a provider routes a conversation by, by its own host. OpenCode's Go plan refuses a chat without
/// `x-opencode-session`, a name that stays the same for each turn of one conversation. Sepia names it by a hash of the
/// conversation's opening, its first two messages, which every later turn repeats. The hash holds nothing it was made
/// from. Nothing for any other host.
pub fn routing_headers(url: &str, path: &str, body: &Value) -> Vec<(&'static str, String)> {
    let host = hosts::parse(url).map(|a| a.host).unwrap_or_default();
    if host != "opencode.ai" || path != "chat/completions" {
        return Vec::new();
    }
    let opening: Vec<&Value> = body["messages"].as_array().into_iter().flatten().take(2).collect();
    let hash = Sha256::digest(json!([body["model"], opening]).to_string().as_bytes());
    vec![("x-opencode-session", hash.iter().take(16).map(|b| format!("{b:02x}")).collect::<String>())]
}

/// How many characters of a key in a row mark a word as holding it.
const KEY_PIECE: usize = 8;

/// Takes the key out of anything that's going to be shown, in case a service repeats it: the key itself, any word
/// holding eight of its characters in a row, and any word a provider has masked a key in, such as `sk-proj-****abcd`.
pub fn scrub(text: &str, key: Option<&str>) -> String {
    let Some(key) = key.filter(|k| !k.is_empty()) else { return text.chars().take(400).collect() };
    let cleaned = text.replace(key, "[key]");
    let key: Vec<char> = key.chars().collect();
    let pieces: Vec<String> = key.windows(KEY_PIECE).map(|w| w.iter().collect()).collect();
    let holds_key = |word: &str| word.contains("****") || pieces.iter().any(|p| word.contains(p.as_str()));
    let mut out = String::new();
    let mut word = String::new();
    for c in cleaned.chars().chain(std::iter::once(' ')) {
        if c.is_alphanumeric() || "-_.~+/=*".contains(c) {
            word.push(c);
            continue;
        }
        out.push_str(if holds_key(&word) { "[key]" } else { &word });
        word.clear();
        out.push(c);
    }
    out.pop();
    out.chars().take(400).collect()
}

/// What a provider's error reply may say. It can repeat what was sent, which may hold what a source holds, so it's only
/// shown for a test, which sends nothing of the firm's. Otherwise only its status is kept.
#[derive(Clone, Copy, PartialEq)]
enum Said {
    Shown,
    StatusOnly,
}

fn post(endpoint: &Endpoint, path: &str, body: &Value, items: i32, said: Said) -> (Result<Value, String>, Exchange) {
    // A test is waited on by a person, so it gives up sooner.
    post_within(endpoint, path, body, items, said, ATTEMPTS, if said == Said::Shown { TEST_TIMEOUT } else { TIMEOUT })
}

fn post_within(endpoint: &Endpoint, path: &str, body: &Value, items: i32, said: Said, attempts: u32, timeout: Duration) -> (Result<Value, String>, Exchange) {
    let text = body.to_string();
    let mut exchange = Exchange {
        endpoint: endpoint.name.clone(),
        model: endpoint.model.clone(),
        runs: endpoint.runs.clone(),
        request_sha256: Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect(),
        request_bytes: text.len() as i32,
        items,
        ..Exchange::default()
    };
    let started = Instant::now();
    let key = match &endpoint.key_env {
        None => None,
        // Checked here, where the key is read, so an endpoint saved before the rule can't read another variable.
        Some(name) => match keys::read(name) {
            Ok(Some(key)) => Some(key),
            Ok(None) => match &endpoint.sealed_key {
                Some(opened) => Some(opened.0.clone()),
                None => {
                    exchange.outcome = "no_key".to_string();
                    return (Err(format!("This model has no key, so nothing was sent. Paste its key in Build's Agents, or set {name} where Sepia runs.")), exchange);
                }
            },
            Err(why) => {
                exchange.outcome = "refused".to_string();
                return (Err(why), exchange);
            }
        },
    };
    if let Err(why) = check_url(&endpoint.url, &endpoint.runs, key.is_some()) {
        exchange.outcome = "refused".to_string();
        return (Err(why), exchange);
    }
    // No redirects: a reply from the endpoint can't send the request, or its key, somewhere `check_url` didn't look at.
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(timeout)).http_status_as_error(false).max_redirects(0).build().into();
    let url = format!("{}/{path}", endpoint.url);
    let mut last = String::new();
    for attempt in 0..attempts {
        exchange.attempts = attempt as i32 + 1;
        let mut request = agent.post(&url).header("Content-Type", "application/json");
        if let Some(key) = &key {
            request = request.header("Authorization", &format!("Bearer {key}"));
            // Anthropic's and Azure's own headers for a key, sent only to their own hosts.
            for (name, value) in provider_headers(&endpoint.url, key) {
                request = request.header(name, &value);
            }
        }
        for (name, value) in routing_headers(&endpoint.url, path, body) {
            request = request.header(name, &value);
        }
        match request.send(&text) {
            Ok(mut response) => {
                let status = response.status().as_u16();
                let wait = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
                let reply = response.body_mut().read_to_string().unwrap_or_default();
                exchange.reply_bytes = reply.len() as i32;
                exchange.status = Some(status);
                if (200..300).contains(&status) {
                    exchange.millis = started.elapsed().as_millis().min(i32::MAX as u128) as i32;
                    exchange.outcome = "ok".to_string();
                    return match serde_json::from_str(&reply) {
                        Ok(value) => (Ok(value), exchange),
                        Err(_) => {
                            exchange.outcome = "bad_reply".to_string();
                            (Err("The model's reply wasn't JSON.".to_string()), exchange)
                        }
                    };
                }
                last = match said {
                    Said::Shown => format!("{status} {}", scrub(&reply, key.as_deref())),
                    Said::StatusOnly => format!("status {status}. Paste its key again in Build's Agents to see what it says"),
                };
                if said == Said::Shown {
                    exchange.said = last.clone();
                }
                if status != 429 && status < 500 {
                    exchange.millis = started.elapsed().as_millis().min(i32::MAX as u128) as i32;
                    exchange.outcome = format!("status_{status}");
                    return (Err(format!("The model's endpoint said: {last}.")), exchange);
                }
                if attempt + 1 < ATTEMPTS {
                    std::thread::sleep(Duration::from_secs(wait.unwrap_or(1 << attempt).min(30)));
                }
            }
            Err(e) => {
                last = scrub(&e.to_string(), key.as_deref());
                exchange.status = None;
                if said == Said::Shown {
                    exchange.said = last.clone();
                }
                if attempt + 1 < ATTEMPTS {
                    std::thread::sleep(Duration::from_secs(1 << attempt));
                }
            }
        }
    }
    exchange.millis = started.elapsed().as_millis().min(i32::MAX as u128) as i32;
    exchange.outcome = "gave_up".to_string();
    (Err(format!("The model's endpoint kept failing: {last}.")), exchange)
}

/// One turn of a conversation. Asking again is safe, because a model's turn changes nothing by itself. A failure says
/// only the reply's status, never what the provider wrote back, which can repeat what was sent.
pub fn chat(endpoint: &Endpoint, messages: &[Value], tools: &[Value]) -> (Result<Reply, String>, Exchange) {
    chat_with(endpoint, messages, tools, Said::StatusOnly)
}

fn chat_with(endpoint: &Endpoint, messages: &[Value], tools: &[Value], said: Said) -> (Result<Reply, String>, Exchange) {
    let mut body = json!({ "model": endpoint.model, "messages": messages });
    if !tools.is_empty() {
        body["tools"] = json!(tools);
        body["tool_choice"] = json!("auto");
    }
    let (reply, mut exchange) = post(endpoint, "chat/completions", &body, messages.len() as i32, said);
    let value = match reply {
        Ok(value) => value,
        Err(why) => return (Err(why), exchange),
    };
    exchange.prompt_tokens = value["usage"]["prompt_tokens"].as_i64().map(|n| n as i32);
    exchange.completion_tokens = value["usage"]["completion_tokens"].as_i64().map(|n| n as i32);
    let message = &value["choices"][0]["message"];
    if !message.is_object() {
        exchange.outcome = "bad_reply".to_string();
        return (Err("The model's reply held no message.".to_string()), exchange);
    }
    let tool_calls: Vec<ToolCall> = message["tool_calls"]
        .as_array()
        .map(|calls| {
            calls
                .iter()
                .map(|c| ToolCall {
                    id: c["id"].as_str().unwrap_or_default().to_string(),
                    name: c["function"]["name"].as_str().unwrap_or_default().to_string(),
                    arguments: c["function"]["arguments"].as_str().unwrap_or("{}").to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    let content = message["content"].as_str().filter(|c| !c.trim().is_empty()).map(str::to_string);
    let mut turn = json!({ "role": "assistant", "content": content });
    if !tool_calls.is_empty() {
        turn["tool_calls"] = message["tool_calls"].clone();
    }
    (Ok(Reply { message: turn, content, tool_calls }), exchange)
}

/// Turns texts into vectors, in the order they were given. A failure says only the reply's status, as `chat` does.
pub fn embed(endpoint: &Endpoint, texts: &[String]) -> (Result<Vec<Vec<f32>>, String>, Exchange) {
    embed_with(endpoint, texts, Said::StatusOnly)
}

fn embed_with(endpoint: &Endpoint, texts: &[String], said: Said) -> (Result<Vec<Vec<f32>>, String>, Exchange) {
    let mut body = json!({ "model": endpoint.model, "input": texts, "encoding_format": "float" });
    if let Some(dimensions) = endpoint.dimensions {
        body["dimensions"] = json!(dimensions);
    }
    let (reply, mut exchange) = post(endpoint, "embeddings", &body, texts.len() as i32, said);
    let value = match reply {
        Ok(value) => value,
        Err(why) => return (Err(why), exchange),
    };
    exchange.prompt_tokens = value["usage"]["prompt_tokens"].as_i64().map(|n| n as i32);
    let mut found: Vec<(i64, Vec<f32>)> = value["data"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let vector = item["embedding"].as_array().map(|v| v.iter().filter_map(Value::as_f64).map(|x| x as f32).collect()).unwrap_or_default();
                    (item["index"].as_i64().unwrap_or(i as i64), vector)
                })
                .collect()
        })
        .unwrap_or_default();
    found.sort_by_key(|(index, _)| *index);
    if found.len() != texts.len() || found.iter().any(|(_, v)| v.is_empty()) {
        exchange.outcome = "bad_reply".to_string();
        return (Err("The embedding endpoint didn't give one vector for each text.".to_string()), exchange);
    }
    (Ok(found.into_iter().map(|(_, v)| v).collect()), exchange)
}

/// Asks how well each passage answers a question, in the order they were given, more for better. It speaks the one way of
/// asking that Cohere, Jina, Voyage, vLLM and llama.cpp share: `POST /rerank` with a question and documents, and nothing
/// that only some of them know. A failure says only the reply's status, as `chat` does.
pub fn rerank(endpoint: &Endpoint, question: &str, passages: &[String]) -> (Result<Vec<f64>, String>, Exchange) {
    rerank_with(endpoint, question, passages, Said::StatusOnly)
}

fn rerank_with(endpoint: &Endpoint, question: &str, passages: &[String], said: Said) -> (Result<Vec<f64>, String>, Exchange) {
    let body = json!({ "model": endpoint.model, "query": question, "documents": passages });
    let timeout = if said == Said::Shown { TEST_TIMEOUT } else { RERANK_TIMEOUT };
    let (reply, mut exchange) = post_within(endpoint, "rerank", &body, passages.len() as i32, said, 1, timeout);
    let value = match reply {
        Ok(value) => value,
        Err(why) => return (Err(why), exchange),
    };
    exchange.prompt_tokens = ["/usage/total_tokens", "/usage/prompt_tokens", "/meta/billed_units/input_tokens", "/meta/tokens/input_tokens"]
        .iter()
        .find_map(|at| value.pointer(at).and_then(Value::as_f64))
        .map(|n| n as i32);
    let found = value["results"].as_array().or(value["data"].as_array()).or(value.as_array());
    let mut scores: Vec<Option<f64>> = vec![None; passages.len()];
    for item in found.into_iter().flatten() {
        let score = item["relevance_score"].as_f64().or(item["score"].as_f64()).filter(|s| s.is_finite());
        if let (Some(index), Some(score)) = (item["index"].as_u64(), score)
            && let Some(place) = scores.get_mut(index as usize)
        {
            *place = Some(score);
        }
    }
    match scores.into_iter().collect::<Option<Vec<f64>>>() {
        Some(scores) => (Ok(scores), exchange),
        None => {
            exchange.outcome = "bad_reply".to_string();
            (Err("The reranking endpoint didn't give one score for each passage.".to_string()), exchange)
        }
    }
}

/// Asks a model, with the conversation so far and the tools it may call, and puts the exchange on the record. A call
/// that can't be logged gives nothing back, and a model's failure is said in Sepia's words, never as an answer.
pub fn chat_on_record<C: GenericClient>(client: &mut C, purpose: &Purpose, endpoint: &Endpoint, messages: &[Value], tools: &[Value]) -> Result<Reply, String> {
    let (reply, exchange) = chat(endpoint, messages, tools);
    if log(client, purpose, &exchange).is_err() {
        return Err("A call to the model couldn't be logged, so the session stopped.".to_string());
    }
    reply
}

/// Puts a call on the record.
pub fn log<C: GenericClient>(client: &mut C, purpose: &Purpose, exchange: &Exchange) -> Result<(), postgres::Error> {
    client.execute(
        "INSERT INTO sepia.model_calls (job, endpoint, model, runs, actor_id, session_id, level_cap, request_sha256, request_bytes, reply_bytes, prompt_tokens, completion_tokens, items, attempts, millis, outcome)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
        &[
            &purpose.job,
            &exchange.endpoint,
            &exchange.model,
            &exchange.runs,
            &purpose.actor_id,
            &purpose.session_id,
            &purpose.level_cap,
            &exchange.request_sha256,
            &exchange.request_bytes,
            &exchange.reply_bytes,
            &exchange.prompt_tokens,
            &exchange.completion_tokens,
            &exchange.items,
            &exchange.attempts,
            &exchange.millis,
            &exchange.outcome,
        ],
    )?;
    Ok(())
}

/// What a test is on the record as.
pub fn test_purpose() -> Purpose {
    Purpose { job: "test".to_string(), ..Purpose::default() }
}

/// Sends a small request, so a person can see that an endpoint works before giving it a job.
pub fn test_chat<C: GenericClient>(client: &mut C, endpoint: &Endpoint) -> Result<(), String> {
    // A test sends nothing of the firm's, so what the provider says back is shown, to help set it up.
    let (reply, exchange) = chat_with(endpoint, &[json!({ "role": "user", "content": "Say ok." })], &[], Said::Shown);
    log(client, &test_purpose(), &exchange).map_err(|e| e.to_string())?;
    reply.map(|_| ())
}

/// The same for an embedding endpoint, which also says how long its vectors are.
pub fn test_embed<C: GenericClient>(client: &mut C, endpoint: &Endpoint) -> Result<usize, String> {
    let (vectors, exchange) = embed_with(endpoint, &["ok".to_string()], Said::Shown);
    log(client, &test_purpose(), &exchange).map_err(|e| e.to_string())?;
    vectors.map(|v| v[0].len())
}

/// The same for a reranking endpoint: whether it puts the one of two passages that answers a question first.
pub fn test_rerank<C: GenericClient>(client: &mut C, endpoint: &Endpoint) -> Result<(), String> {
    let (order, exchange) = small_rerank(endpoint);
    log(client, &test_purpose(), &exchange).map_err(|e| e.to_string())?;
    order
}

fn small_rerank(endpoint: &Endpoint) -> (Result<(), String>, Exchange) {
    let passages = ["The sky is blue.", "Two and two make four."].map(str::to_string);
    let (scores, exchange) = rerank_with(endpoint, "How much is two and two?", &passages, Said::Shown);
    let sorted = scores.and_then(|s| if s[1] > s[0] { Ok(()) } else { Err("It put the wrong one of two passages first, so it may not be a model for reranking.".to_string()) });
    (sorted, exchange)
}

/// How a tiny request to a model went: how long it took, and if it failed, why in Sepia's words, the last status and
/// outcome, and what the provider said, the key taken out.
#[derive(Debug, Clone, Default)]
pub struct Tried {
    pub millis: i32,
    pub failed: Option<String>,
    pub outcome: String,
    pub status: Option<u16>,
    pub said: String,
    /// How long an embedding model's vectors are.
    pub length: Option<usize>,
}

fn tried<T>(result: Result<T, String>, exchange: Exchange) -> (Option<T>, Tried) {
    let (ok, failed) = match result {
        Ok(value) => (Some(value), None),
        Err(why) => (None, Some(why)),
    };
    (ok, Tried { millis: exchange.millis, failed, outcome: exchange.outcome, status: exchange.status, said: exchange.said, length: None })
}

/// Tries a chat model with a tiny request that holds nothing of the firm's, as setup does as a model is picked, before
/// anything is kept. On the record as a test.
pub fn try_chat<C: GenericClient>(client: &mut C, endpoint: &Endpoint) -> Tried {
    let (reply, exchange) = chat_with(endpoint, &[json!({ "role": "user", "content": "Say ok." })], &[], Said::Shown);
    let _ = log(client, &test_purpose(), &exchange);
    tried(reply, exchange).1
}

/// The same for an embedding model, which also says how long its vectors are.
pub fn try_embed<C: GenericClient>(client: &mut C, endpoint: &Endpoint) -> Tried {
    let (vectors, exchange) = embed_with(endpoint, &["ok".to_string()], Said::Shown);
    let _ = log(client, &test_purpose(), &exchange);
    let (vectors, mut tried) = tried(vectors, exchange);
    tried.length = vectors.map(|v| v[0].len());
    tried
}

/// The same for a reranking model.
pub fn try_rerank<C: GenericClient>(client: &mut C, endpoint: &Endpoint) -> Tried {
    let (order, exchange) = small_rerank(endpoint);
    let _ = log(client, &test_purpose(), &exchange);
    let mut tried = tried(order, exchange).1;
    // It answered, and it's what it answered that's wrong, which Sepia's own words say.
    if tried.failed.is_some() && tried.outcome == "ok" {
        tried.outcome = "refused".to_string();
    }
    tried
}

#[cfg(test)]
mod tests {
    use super::{check_url_with, routing_headers, scrub};
    use serde_json::{json, Value};

    #[test]
    fn a_metadata_address_needs_the_operators_say_so_but_a_firms_own_network_doesnt() {
        for url in ["http://169.254.169.254/latest", "https://metadata.google.internal/v1", "http://[fe80::1]/v1", "http://0.0.0.0:8000/v1"] {
            let refused = check_url_with(url, "inside", false, false).unwrap_err();
            assert!(refused.contains("SEPIA_ALLOW_LOCAL_SERVICES=1"), "{url}: {refused}");
            assert!(check_url_with(url, "inside", false, true).is_ok(), "{url}");
        }
        for url in ["http://127.0.0.1:11434/v1", "http://10.0.0.5:8000/v1", "http://192.168.1.20:11434/v1", "http://100.64.0.7/v1", "https://models.internal/v1"] {
            assert!(check_url_with(url, "inside", false, false).is_ok(), "{url}");
        }
        assert!(check_url_with("https://api.openai.com/v1", "external", true, false).is_ok());
        // A key still never goes over plain http to another host.
        assert!(check_url_with("http://10.0.0.5/v1", "inside", true, true).is_err());
    }

    #[test]
    fn a_key_is_taken_out_of_what_a_provider_says_whole_in_part_or_masked() {
        let key = "sk-proj-hunter2hunter2abcd";
        let said = format!("401 {{\"message\":\"Incorrect API key provided: {key}. Also sk-proj-********abcd and Bearer hunter2hunter2.\"}}");
        let shown = scrub(&said, Some(key));
        assert!(!shown.contains("hunter2") && !shown.contains("****"), "{shown}");
        assert!(shown.starts_with("401 {\"message\":\"Incorrect API key provided: [key]."), "{shown}");
        assert_eq!(scrub("400 plan not allowed", Some(key)), "400 plan not allowed", "nothing else changes");
        assert_eq!(scrub("a reply", None), "a reply");
    }

    #[test]
    fn opencode_gets_one_session_name_per_conversation_and_no_other_host_gets_one() {
        let go = "https://opencode.ai/zen/go/v1";
        let first = json!({ "model": "m", "messages": [{ "role": "system", "content": "s" }, { "role": "user", "content": "the firm's question" }] });
        let mut later = first.clone();
        later["messages"].as_array_mut().unwrap().push(json!({ "role": "assistant", "content": "an answer" }));
        let other = json!({ "model": "m", "messages": [{ "role": "system", "content": "s" }, { "role": "user", "content": "another question" }] });
        let name = |body: &Value| routing_headers(go, "chat/completions", body);
        assert_eq!(name(&first), name(&later), "a later turn keeps its conversation's name");
        assert_ne!(name(&first), name(&other), "another conversation gets another name");
        let (header, value) = &name(&first)[0];
        assert_eq!(*header, "x-opencode-session");
        assert!(!value.contains("firm") && value.len() == 32, "{value}");
        assert!(routing_headers("https://api.openai.com/v1", "chat/completions", &first).is_empty());
        assert!(routing_headers("https://opencode.ai.example.com/v1", "chat/completions", &first).is_empty());
        assert!(routing_headers(go, "embeddings", &first).is_empty());
    }
}
