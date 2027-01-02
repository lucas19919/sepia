//! Signing in from a person's own AI by Sepia's address alone, over HTTP as the AI and the browser each do it. Ida's AI
//! gets a token only once she allows it, signed in as herself, and it opens MCP and nothing else.

use crate::setup::{Served, WITH_TYPES, request};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const VERIFIER: &str = "a-verifier-that-is-at-least-forty-three-characters-long";
const BACK: &str = "http://localhost:51234/callback";

struct Ai<'w> {
    w: &'w Served,
    client_id: String,
}

impl<'w> Ai<'w> {
    fn new(w: &'w Served) -> Self {
        let body = json!({ "client_name": "Claude Code", "redirect_uris": ["http://localhost/callback"] }).to_string();
        let (status, _, made) = request(w.port, "POST", "/api/oauth/register", "Content-Type: application/json\r\n", &body);
        assert_eq!(status, 201, "{made}");
        let made: Value = serde_json::from_str(&made).unwrap();
        Self { w, client_id: made["client_id"].as_str().unwrap().to_string() }
    }

    /// What the AI sends the browser with, and the person's answer to it.
    fn asks(&self, allow: Option<bool>) -> Value {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()));
        let mut asked = json!({ "response_type": "code", "client_id": self.client_id, "redirect_uri": BACK, "state": "s 1", "code_challenge": challenge, "code_challenge_method": "S256", "resource": format!("http://localhost:{}/api/mcp", self.w.port) });
        if let Some(allow) = allow {
            asked["allow"] = json!(allow);
        }
        asked
    }

    /// Allows it, signed in as `who`, and gives the code it's sent back with.
    fn allowed(&self, who: &str) -> String {
        let (status, answered) = self.w.post("/api/me/ai-sign-in", &self.host(who), self.asks(Some(true)));
        assert_eq!(status, 200, "{answered}");
        let to = answered["to"].as_str().unwrap();
        assert!(to.starts_with(&format!("{BACK}?code=sepia_code_")) && to.contains("&state=s%201&iss=http%3A%2F%2Flocalhost"), "{to}");
        to.split("code=").nth(1).unwrap().split('&').next().unwrap().to_string()
    }

    fn host(&self, who: &str) -> String {
        format!("Host: localhost:{}\r\n{who}", self.w.port)
    }

    fn token(&self, form: &str) -> (u16, Value) {
        let (status, head, body) = request(self.w.port, "POST", "/api/oauth/token", &self.host("Content-Type: application/x-www-form-urlencoded\r\n"), form);
        assert!(head.to_lowercase().contains("cache-control: no-store"), "{head}");
        (status, serde_json::from_str(&body).unwrap())
    }

    fn by_code(&self, code: &str, verifier: &str) -> (u16, Value) {
        self.token(&format!("grant_type=authorization_code&code={code}&client_id={}&redirect_uri=http%3A%2F%2Flocalhost%3A51234%2Fcallback&code_verifier={verifier}", self.client_id))
    }

    fn renewed(&self, renewal: &Value) -> (u16, Value) {
        self.token(&format!("grant_type=refresh_token&refresh_token={}&client_id={}", renewal.as_str().unwrap(), self.client_id))
    }

    /// One MCP message, with the session it was answered on.
    fn mcp(&self, token: &Value, session: &str, method: &str) -> (u16, String, String) {
        let headers = format!("Content-Type: application/json\r\nAuthorization: Bearer {}\r\n{session}", token.as_str().unwrap_or_default());
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude-code", "version": "1" } } });
        request(self.w.port, "POST", "/api/mcp", &headers, &message.to_string())
    }
}

fn session_of(head: &str) -> String {
    let line = head.lines().find(|l| l.to_lowercase().starts_with("mcp-session-id:")).unwrap();
    format!("Mcp-Session-Id: {}\r\n", line.split_once(':').unwrap().1.trim())
}

#[test]
fn an_ai_finds_out_how_to_sign_in_from_the_address_alone() {
    let w = Served::start(Some(WITH_TYPES));
    let here = format!("Host: localhost:{}\r\n", w.port);
    let base = format!("http://localhost:{}", w.port);
    let (status, head, _) = request(w.port, "POST", "/api/mcp", &here, "{}");
    assert_eq!(status, 401);
    assert!(head.contains(&format!("resource_metadata=\"{base}/.well-known/oauth-protected-resource/api/mcp\"")), "{head}");
    let (_, _, resource) = request(w.port, "GET", "/.well-known/oauth-protected-resource/api/mcp", &here, "");
    let resource: Value = serde_json::from_str(&resource).unwrap();
    assert_eq!((&resource["resource"], &resource["authorization_servers"][0]), (&json!(format!("{base}/api/mcp")), &json!(base)));
    let (_, _, server) = request(w.port, "GET", "/.well-known/oauth-authorization-server", &here, "");
    let server: Value = serde_json::from_str(&server).unwrap();
    assert_eq!(server["issuer"], json!(base));
    assert_eq!(server["code_challenge_methods_supported"], json!(["S256"]));
    let (status, _, guide) = request(w.port, "GET", "/setup.md", &here, "");
    assert!(status == 200 && guide.contains(&format!("{base}/api/mcp")) && !guide.contains("{base}"), "{guide}");
}

#[test]
fn guard_an_ai_connects_only_when_its_person_says_so() {
    let w = Served::start(Some(WITH_TYPES));
    w.first_admin("rosa");
    let ida = w.person("ida", "internal", &[]);
    let ai = Ai::new(&w);

    // Nobody signed in, a page that isn't Sepia's, and a token all get nowhere.
    assert_eq!(w.post("/api/me/ai-sign-in", "", ai.asks(Some(true))).0, 401);
    assert_eq!(request(w.port, "POST", "/api/me/ai-sign-in", &ida, &ai.asks(Some(true)).to_string()).0, 403);
    let (_, by_hand) = w.post("/api/me/ai-tokens", &ida, json!({ "name": "By hand" }));
    let bearer = format!("Authorization: Bearer {}\r\n", by_hand["token"].as_str().unwrap());
    assert_eq!(w.post("/api/me/ai-sign-in", &bearer, ai.asks(Some(true))).0, 403);

    // She's told who asks and where it goes, and nothing is made by looking or by a no.
    let host = ai.host(&ida);
    assert_eq!(w.post("/api/me/ai-sign-in", &host, ai.asks(None)), (200, json!({ "name": "Claude Code", "back_to": "localhost", "on_this_computer": true })));
    let (_, no) = w.post("/api/me/ai-sign-in", &host, ai.asks(Some(false)));
    assert!(no["to"].as_str().unwrap().contains("error=access_denied") && !no["to"].as_str().unwrap().contains("code="), "{no}");
    for (what, wrong) in [("redirect_uri", "https://evil.example/callback"), ("client_id", "sepia-client.x"), ("code_challenge_method", "plain"), ("code_challenge", ""), ("resource", "https://another.example/api/mcp")] {
        let mut asked = ai.asks(Some(true));
        asked[what] = json!(wrong);
        let (status, refused) = w.post("/api/me/ai-sign-in", &host, asked);
        assert!(status == 400 && refused.get("to").is_none(), "{what}: {refused}");
    }
    assert_eq!(w.client().query_one("SELECT count(*) FROM sepia.ai_sign_ins", &[]).unwrap().get::<_, i64>(0), 0);

    // A code without the AI's own proof is worth nothing, and is used up by the try.
    let code = ai.allowed(&ida);
    assert_eq!(ai.by_code(&code, "someone-elses-verifier").1["error"], "invalid_grant");
    assert_eq!(ai.by_code(&code, VERIFIER).0, 400);
    // One that's run out neither.
    let code = ai.allowed(&ida);
    w.client().execute("UPDATE sepia.ai_sign_ins SET ends_at = now() - interval '1 second'", &[]).unwrap();
    assert_eq!(ai.by_code(&code, VERIFIER).0, 400);

    // With it, the AI is Ida over MCP, and no one anywhere else.
    let code = ai.allowed(&ida);
    let (status, given) = ai.by_code(&code, VERIFIER);
    assert_eq!(status, 200, "{given}");
    assert_eq!(ai.mcp(&given["access_token"], "", "initialize").0, 200);
    let bearer = format!("Authorization: Bearer {}\r\n", given["access_token"].as_str().unwrap());
    for path in ["/api/me", "/api/settings", "/api/audit/export"] {
        assert_eq!(w.get(path, &bearer).0, 401, "{path}");
    }
    assert_eq!(w.post("/tools/orient", &bearer, json!({})).0, 401);
    let (_, listed) = w.get("/api/me/ai-tokens", &ida);
    assert_eq!((&listed["tokens"][0]["name"], &listed["tokens"][0]["signed_in"]), (&json!("Claude Code"), &json!(true)), "{listed}");

    // A code that turns up twice was seen by someone else, so the connection ends.
    assert_eq!(ai.by_code(&code, VERIFIER).0, 400);
    assert_eq!(ai.mcp(&given["access_token"], "", "initialize").0, 401);

    // All of it is on the record, and none of what it proved itself with.
    let audit = w.audit();
    for line in ["ai_sign_in.refuse", "ai_sign_in.allow", "ai_sign_in.connect", "ai_sign_in.code_used_again"] {
        assert!(audit.contains(line), "{line}: {audit}");
    }
    for secret in ["sepia_code_", "sepia_ai_", "sepia_renew_", VERIFIER] {
        assert!(!audit.contains(secret), "{secret} is on the record");
    }
}

#[test]
fn guard_a_connection_is_renewed_by_its_ai_alone_and_ends_when_told() {
    let w = Served::start(Some(WITH_TYPES));
    w.first_admin("rosa");
    let ida = w.person("ida", "internal", &[]);
    let ai = Ai::new(&w);
    let (_, first) = ai.by_code(&ai.allowed(&ida), VERIFIER);
    let (_, head, _) = ai.mcp(&first["access_token"], "", "initialize");
    let session = session_of(&head);

    // An hour on its token has run out. A new one goes on with the same session, and the old one is no good.
    w.client().execute("UPDATE sepia.ai_tokens SET ends_at = now() - interval '1 second'", &[]).unwrap();
    let (status, head, _) = ai.mcp(&first["access_token"], &session, "tools/list");
    assert!(status == 401 && head.contains("error=\"invalid_token\""), "{head}");
    let (status, second) = ai.renewed(&first["refresh_token"]);
    assert_eq!(status, 200, "{second}");
    assert_eq!(ai.mcp(&second["access_token"], &session, "tools/list").0, 200);
    assert_eq!(ai.mcp(&first["access_token"], &session, "tools/list").0, 401);

    // An answer that got lost is asked for again at once. Later, an old renewal token is someone else's, and ends it all.
    let (status, third) = ai.renewed(&first["refresh_token"]);
    assert_eq!(status, 200, "{third}");
    w.client().execute("UPDATE sepia.ai_tokens SET renewed_at = now() - interval '5 minutes'", &[]).unwrap();
    assert_eq!(ai.renewed(&first["refresh_token"]).1["error"], "invalid_grant");
    assert_eq!(ai.mcp(&third["access_token"], "", "initialize").0, 401);
    assert_eq!(ai.renewed(&third["refresh_token"]).0, 400);

    // Connecting again takes the place of its own last connection. She ends it in one press, and its renewal with it.
    let (_, one) = ai.by_code(&ai.allowed(&ida), VERIFIER);
    let (_, two) = ai.by_code(&ai.allowed(&ida), VERIFIER);
    assert_eq!((ai.mcp(&one["access_token"], "", "initialize").0, ai.mcp(&two["access_token"], "", "initialize").0), (401, 200));
    let (_, listed) = w.get("/api/me/ai-tokens", &ida);
    assert_eq!(listed["tokens"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(w.post(&format!("/api/me/ai-tokens/{}/revoke", listed["tokens"][0]["id"]), &ida, json!({})).0, 200);
    assert_eq!((ai.mcp(&two["access_token"], "", "initialize").0, ai.renewed(&two["refresh_token"]).0), (401, 400));

    // A new password ends every connection, and a code that's still on its way.
    let (_, last) = ai.by_code(&ai.allowed(&ida), VERIFIER);
    let code = ai.allowed(&ida);
    sepia_engine::actors::revoke_in(&mut w.client(), "ida").unwrap();
    assert_eq!((ai.mcp(&last["access_token"], "", "initialize").0, ai.renewed(&last["refresh_token"]).0, ai.by_code(&code, VERIFIER).0), (401, 400, 400));
}
