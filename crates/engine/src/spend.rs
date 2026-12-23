//! Spend: what the models cost. Each endpoint has a price per million tokens in and out, set in Settings, and what was
//! spent is worked out from `model_calls`, so it's never kept twice. An agent may have a cap for the month, and so may
//! the firm. A run doesn't start once either is reached. The daily budget on actions counts actions; this counts money.
//!
//! Prices are read as they are now, so a price changed in the middle of a month counts for the whole month. A call to
//! an endpoint with no price costs nothing here, and is counted as unpriced, so nobody mistakes it for free.

use serde_json::{Value, json};

const SETTING: &str = "spend";

/// The most a price per million tokens, or a cap, may be.
const MOST: f64 = 1_000_000_000.0;

/// The firm's spend setting: its currency, and its cap for the month.
fn setting(client: &mut postgres::Client) -> Value {
    client.query_opt("SELECT value FROM sepia.settings WHERE key = $1", &[&SETTING]).ok().flatten().map(|r| r.get::<_, Value>(0)).unwrap_or_else(|| json!({}))
}

pub fn currency(client: &mut postgres::Client) -> String {
    setting(client)["currency"].as_str().unwrap_or("USD").to_string()
}

fn firm_cap(client: &mut postgres::Client) -> Option<f64> {
    setting(client)["most_per_month"].as_f64()
}

fn money(amount: f64, currency: &str) -> Value {
    json!({ "amount": (amount * 10_000.0).round() / 10_000.0, "currency": currency })
}

/// What was spent this month, by one actor or by everyone, and how many calls had no price.
fn this_month(client: &mut postgres::Client, actor: Option<&str>) -> (f64, i64) {
    client
        .query_one(
            "SELECT COALESCE(sum((COALESCE(c.prompt_tokens, 0) * p.input_per_million + COALESCE(c.completion_tokens, 0) * p.output_per_million) / 1e6), 0)::float8,
                    count(*) FILTER (WHERE p.endpoint IS NULL)
             FROM sepia.model_calls c LEFT JOIN sepia.endpoint_prices p ON p.endpoint = c.endpoint
             WHERE c.at >= date_trunc('month', now()) AND ($1::text IS NULL OR c.actor_id = $1)",
            &[&actor],
        )
        .map(|r| (r.get(0), r.get(1)))
        .unwrap_or((0.0, 0))
}

fn agent_cap(client: &mut postgres::Client, agent: &str) -> Option<f64> {
    client.query_opt("SELECT most_spend_per_month FROM sepia.agents WHERE id = $1", &[&agent]).ok().flatten().and_then(|r| r.get(0))
}

/// Why a run for this agent can't start, if it can't: it or the firm has spent what it may this month. Whatever the
/// agent spends counts, previews too, because they cost the same.
pub fn refusal(client: &mut postgres::Client, agent: Option<&str>) -> Option<String> {
    if let Some(cap) = firm_cap(client)
        && this_month(client, None).0 >= cap
    {
        return Some("The firm has spent what it may on models this month, so no agent starts a run until the month is over or the cap is raised.".to_string());
    }
    let agent = agent?;
    let cap = agent_cap(client, agent)?;
    (this_month(client, Some(agent)).0 >= cap).then(|| "This agent has spent what it may on models this month, so it starts no run until the month is over or its cap is raised.".to_string())
}

/// An agent's spend as its page shows it: this month so far, its cap, and the firm's.
pub fn of_agent(client: &mut postgres::Client, agent: &str) -> Value {
    let currency = currency(client);
    let (spent, unpriced) = this_month(client, Some(agent));
    let cap = agent_cap(client, agent);
    let (firm_spent, _) = this_month(client, None);
    let firm = firm_cap(client);
    json!({
        "this_month": money(spent, &currency),
        "most_per_month": cap.map(|c| money(c, &currency)),
        "unpriced_calls": unpriced,
        "reached": cap.is_some_and(|c| spent >= c),
        "firm": { "this_month": money(firm_spent, &currency), "most_per_month": firm.map(|c| money(c, &currency)), "reached": firm.is_some_and(|c| firm_spent >= c) },
    })
}

/// What settings show: each endpoint's price, the firm's cap, and this month so far.
pub fn read(client: &mut postgres::Client) -> Value {
    let currency = currency(client);
    let prices: Vec<Value> = client
        .query("SELECT endpoint, input_per_million, output_per_million FROM sepia.endpoint_prices ORDER BY endpoint", &[])
        .unwrap_or_default()
        .iter()
        .map(|r| json!({ "endpoint": r.get::<_, String>(0), "input_per_million": r.get::<_, f64>(1), "output_per_million": r.get::<_, f64>(2) }))
        .collect();
    let (spent, unpriced) = this_month(client, None);
    let cap = firm_cap(client);
    json!({ "currency": currency, "prices": prices, "this_month": money(spent, &currency), "most_per_month": cap.map(|c| money(c, &currency)), "unpriced_calls": unpriced })
}

fn amount(value: &Value, name: &str) -> Result<Option<f64>, String> {
    match value.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(n) => n.as_f64().filter(|n| (0.0..=MOST).contains(n)).map(Some).ok_or(format!("`{name}` is an amount from 0 up, or null.")),
    }
}

/// Sets an endpoint's price per million tokens in and out. With neither, its price is taken away.
pub fn set_price(client: &mut postgres::Client, endpoint: &str, body: &Value) -> Result<Value, String> {
    if client.query_opt("SELECT 1 FROM sepia.ai_endpoints WHERE name = $1", &[&endpoint]).map_err(|e| e.to_string())?.is_none() {
        return Err(format!("There's no model endpoint called `{endpoint}`."));
    }
    match (amount(body, "input_per_million")?, amount(body, "output_per_million")?) {
        (None, None) => {
            client.execute("DELETE FROM sepia.endpoint_prices WHERE endpoint = $1", &[&endpoint]).map_err(|e| e.to_string())?;
            Ok(json!({ "endpoint": endpoint, "price": null }))
        }
        (Some(input), Some(output)) => {
            client
                .execute(
                    "INSERT INTO sepia.endpoint_prices (endpoint, input_per_million, output_per_million) VALUES ($1, $2, $3)
                     ON CONFLICT (endpoint) DO UPDATE SET input_per_million = $2, output_per_million = $3",
                    &[&endpoint, &input, &output],
                )
                .map_err(|e| e.to_string())?;
            Ok(json!({ "endpoint": endpoint, "input_per_million": input, "output_per_million": output }))
        }
        _ => Err("Give both `input_per_million` and `output_per_million`, or neither to take the price away.".to_string()),
    }
}

/// Sets the firm's cap for the month, or an agent's with `agent`, and the firm's currency. `null` takes a cap away.
pub fn set_cap(client: &mut postgres::Client, body: &Value) -> Result<Value, String> {
    let cap = amount(body, "most_per_month")?;
    if let Some(agent) = body["agent"].as_str() {
        let changed = client.execute("UPDATE sepia.agents SET most_spend_per_month = $2 WHERE id = $1", &[&agent, &cap]).map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err(format!("There's no agent called `{agent}`."));
        }
        return Ok(json!({ "agent": agent, "most_per_month": cap }));
    }
    let mut value = setting(client);
    if body.get("most_per_month").is_some() {
        value["most_per_month"] = json!(cap);
    }
    if let Some(currency) = body.get("currency") {
        let currency = currency.as_str().map(str::trim).filter(|c| c.len() == 3 && c.chars().all(|ch| ch.is_ascii_uppercase())).ok_or("A currency is its three-letter code, such as EUR.")?;
        value["currency"] = json!(currency);
    }
    client
        .execute("INSERT INTO sepia.settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = $2", &[&SETTING, &value])
        .map_err(|e| e.to_string())?;
    Ok(json!({ "spend": value }))
}

/// An agent's cap as a request gives it, if it does: an amount, or null for none.
pub fn cap_in(body: &Value) -> Result<Option<Option<f64>>, String> {
    if body.get("most_spend_per_month").is_none() {
        return Ok(None);
    }
    amount(body, "most_spend_per_month").map(Some)
}
