//! Signing in: with a password, the firm's identity provider, an invite or the first run's code, and knowing whose
//! account each request after that is from.

use super::App;
use super::request::*;
use sepia_engine::{Actor, Engine};
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response};

const COOKIE: &str = "sepia_login";

/// The cookie that shows a browser started the sign-in with the identity provider it's finishing (see `oidc`).
const OIDC_COOKIE: &str = "sepia_oidc";

pub(super) fn login_cookie(request: &Request) -> Option<String> {
    cookie(request, COOKIE)
}

pub(super) fn cookie_header(app: &App, value: &str, max_age: i64) -> Header {
    let secure = if app.secure_cookie { "; Secure" } else { "" };
    header("Set-Cookie", &format!("{COOKIE}={value}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}{secure}"))
}

fn oidc_cookie_header(app: &App, value: &str, max_age: i64) -> Header {
    let secure = if app.secure_cookie { "; Secure" } else { "" };
    header("Set-Cookie", &format!("{OIDC_COOKIE}={value}; HttpOnly; SameSite=Lax; Path=/api/sign-in/oidc; Max-Age={max_age}{secure}"))
}

/// Puts a sign-in, a sign-out, or a request refused before it reached the guard on the record: who, if anyone is
/// known, and how it went. Never a password, token, secret or code.
pub(super) fn audit(engine: &mut Engine<'_>, who: Option<&sepia_engine::Actor>, id: &str, tool: &str, args: &Value, outcome: &str) {
    // Nobody's clearance applies to someone refused, so their level is logged as -1, as a refused call's is.
    let (level, compartments): (i32, Vec<String>) = match who {
        Some(actor) => (actor.clearance.level as i32, actor.clearance.compartments.iter().cloned().collect()),
        None => (-1, Vec::new()),
    };
    let through = engine.through().map(str::to_string);
    let version = engine.compiled.version.clone();
    let entry = sepia_engine::audit::Entry { actor_id: &id, level, compartments: &compartments, model_version: &version, tool, args, outcome, through: through.as_deref(), ..Default::default() };
    if let Err(e) = engine.audit(&entry) {
        eprintln!("sepia: a {tool} couldn't be put on the record: {e}");
    }
}

/// The account someone just signed in as, at its clearance now, for the record.
fn account(engine: &mut Engine<'_>, id: &str) -> Option<sepia_engine::Actor> {
    sepia_engine::actors::current(&mut engine.client, &engine.compiled.ontology, id).ok()
}

/// The routes that sign someone in, which need no account. Gives the request back if it's for none of them.
pub(super) fn route(engine: &mut Engine<'_>, app: &App, request: Request, method: &Method, url: &str) -> Option<Request> {
    if let Some(secret) = url.strip_prefix("/api/invite/") {
        // An invite's link lets one person choose their password once, and signs them in.
        invite_route(engine, app, request, method, secret);
        return None;
    }
    match (method, url) {
        (Method::Post, "/api/sign-in") => sign_in(engine, app, request),
        // A new install, before anyone may manage it: whether its first admin can be made, and making them.
        (Method::Get, "/api/first-run") => match sepia_engine::first_run::open(engine) {
            // Whether making the first admin begins the guided setup, which only a new, empty workspace has.
            Ok(open) => {
                let setup = open && sepia_engine::setup::would_begin(engine);
                reply(request, 200, &json!({ "first_admin": open, "setup": setup }))
            }
            Err(_) => reply(request, 503, &store_unavailable()),
        },
        (Method::Post, "/api/first-run") => first_admin(engine, app, request),
        // Signing in with the firm's identity provider, which anyone may start, and which only lets in a person who
        // already has an account here.
        (Method::Get, "/api/sign-in/options") => {
            let offered = sepia_engine::oidc::options(&mut engine.client);
            reply(request, 200, &offered);
        }
        (Method::Get, "/api/sign-in/oidc") => start_with_provider(engine, app, request),
        (Method::Get, "/api/sign-in/oidc/callback") => finish_with_provider(engine, app, request),
        _ => return Some(request),
    }
    None
}

/// Sends the browser to the identity provider. It keeps a cookie that only lets it finish the sign-in it started, which
/// is sent when the provider sends the browser back, as SameSite=Lax allows, and is no use once that's done.
fn start_with_provider(engine: &mut Engine<'_>, app: &App, request: Request) {
    match sepia_engine::oidc::start(engine) {
        Ok((location, binding)) => {
            let kept = oidc_cookie_header(app, &binding, i64::from(sepia_engine::oidc::BINDING_SECONDS));
            reply_with(request, 302, &json!({}), vec![header("Location", &location), kept])
        }
        Err(why) => reply_with(request, 302, &json!({}), vec![header("Location", &format!("/?sign_in_problem={}", query_text(&why)))]),
    }
}

/// The browser back from the identity provider: signed in, or told why not.
fn finish_with_provider(engine: &mut Engine<'_>, app: &App, request: Request) {
    let query = request.url().split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
    let (kept, from) = (cookie(&request, OIDC_COOKIE), source(app, &request));
    let used = oidc_cookie_header(app, "", 0);
    match sepia_engine::oidc::finish(engine, &query, kept.as_deref()) {
        Ok((id, login)) => {
            let who = account(engine, &id);
            audit(engine, who.as_ref(), &id, "sign_in", &json!({ "via": "oidc", "source": from }), "ok");
            let max_age = i64::from(sepia_engine::actors::LOGIN_HOURS) * 3600;
            reply_with(request, 302, &json!({}), vec![cookie_header(app, &login, max_age), used, header("Location", "/")])
        }
        Err(why) => {
            audit(engine, None, "anonymous", "sign_in", &json!({ "via": "oidc", "why": why, "source": from }), "refused");
            reply_with(request, 302, &json!({}), vec![used, header("Location", &format!("/?sign_in_problem={}", query_text(&why)))])
        }
    }
}

/// Whose account a request is from, and what it showed to say so: a program its token, a browser its sign-in.
pub(super) struct Who {
    pub actor: Actor,
    pub token: Option<String>,
    pub login: Option<String>,
}

/// Who a request is from, with the request. If it's nobody Sepia knows, it has been answered.
pub(super) fn known(engine: &mut Engine<'_>, app: &App, request: Request, method: &Method, url: &str) -> Option<(Request, Who)> {
    // A program says who it is with its token, and a browser with the cookie it got when it signed in.
    let token = bearer(&request);
    let login = if token.is_none() { login_cookie(&request) } else { None };
    if token.is_none() && login.is_none() && comes_back(method, url) {
        come_back(request, url);
        return None;
    }
    let actor = match (&token, &login) {
        (Some(token), _) => engine.authenticate(token),
        (None, Some(login)) => engine.signed_in(login),
        (None, None) => {
            reply(request, 401, &json!({ "error": "not_authorised", "message": "Sign in, or give your token as a bearer token." }));
            return None;
        }
    };
    // The store failing while it looks says nothing about the account, so the browser keeps its sign-in.
    if let Err(e) = &actor
        && e.downcast_ref::<postgres::Error>().is_some()
    {
        eprintln!("sepia: the store failed while checking who a request came from: {e}");
        reply(request, 503, &store_unavailable());
        return None;
    }
    // Unknown routes are only told apart from known ones after this, so nothing is learned without an account.
    let Ok(actor) = actor else {
        // A token that isn't an account's goes on the record, as whose it was if it ever was anyone's, never itself.
        if let Some(token) = &token {
            let id = sepia_engine::actors::id_of(&mut engine.client, token).unwrap_or_else(|| "unknown".to_string());
            let from = source(app, &request);
            audit(engine, None, &id, "http", &json!({ "route": url, "source": from }), "not_authorised");
        }
        let mut expired = Vec::new();
        if login.is_some() {
            expired.push(cookie_header(app, "", 0));
        }
        reply_with(request, 401, &json!({ "error": "not_authorised", "message": "This account can't be used, or its sign-in has ended." }), expired);
        return None;
    };
    // A browser sends its cookie wherever a request comes from, so a change only counts if Sepia's own screens sent
    // it. Another site can't add this header without asking first, and nothing here says yes.
    if login.is_some() && *method != Method::Get && header_value(&request, "X-Sepia") != Some("1") {
        reply(request, 403, &json!({ "error": "not_from_sepia", "message": "This has to come from Sepia's own screens." }));
        return None;
    }
    Some((request, Who { actor, token, login }))
}

fn sign_in(engine: &mut Engine<'_>, app: &App, mut request: Request) {
    // Only Sepia's own screen signs in, so another site can't sign a browser in as an account it chose.
    if !from_sepia(&request) {
        return reply(request, 403, &json!({ "error": "not_from_sepia", "message": "This has to come from Sepia's own screens.", "fix": "Sign in on Sepia's sign-in screen." }));
    }
    let body = match body_of(&mut request) {
        Ok(body) => body,
        Err(why) => return reply(request, 400, &why),
    };
    let (name, password) = (body["name"].as_str().unwrap_or_default(), body["password"].as_str().unwrap_or_default());
    let from = source(app, &request);
    match engine.sign_in(name, password, &from) {
        Ok(login) => {
            let who = account(engine, name);
            audit(engine, who.as_ref(), name, "sign_in", &json!({ "via": "password", "source": from }), "ok");
            let max_age = i64::from(sepia_engine::actors::LOGIN_HOURS) * 3600;
            reply_with(request, 200, &json!({ "signed_in": name }), vec![cookie_header(app, &login, max_age)]);
        }
        Err(why) => match why.downcast_ref::<sepia_engine::actors::Refused>() {
            Some(refused) => {
                audit(engine, None, "anonymous", "sign_in", &json!({ "via": "password", "name": name, "source": from }), refused.code);
                reply(request, 401, &json!({ "error": "not_signed_in", "message": refused.message }));
            }
            // Anything else is Sepia's own trouble, such as its store, which goes to the log and not the screen.
            None => {
                eprintln!("sepia: a sign-in couldn't be checked: {why}");
                reply(request, 503, &store_unavailable());
            }
        },
    }
}

/// Makes the first admin with the code from the server's log, and signs them in.
fn first_admin(engine: &mut Engine<'_>, app: &App, mut request: Request) {
    // Only Sepia's own screen makes the first admin, so another site can't sign a browser in as one it made.
    if !from_sepia(&request) {
        return reply(request, 403, &json!({ "error": "not_from_sepia", "message": "This has to come from Sepia's own screens." }));
    }
    let body = match body_of(&mut request) {
        Ok(body) => body,
        Err(why) => return reply(request, 400, &why),
    };
    let field = |name: &str| body[name].as_str().unwrap_or_default().to_string();
    let (code, name, password) = (field("code"), field("name"), field("password"));
    // Their name as people read it, such as "Ida Berg", beside the sign-in name `name`.
    let full_name = field("full_name");
    match sepia_engine::first_run::make_named_admin(engine, &code, &name, &full_name, &password) {
        Ok(login) => {
            // On a new, empty workspace, the first admin goes on to the guided setup.
            sepia_engine::setup::begin(engine, name.trim());
            let max_age = i64::from(sepia_engine::actors::LOGIN_HOURS) * 3600;
            reply_with(request, 200, &json!({ "signed_in": name.trim() }), vec![cookie_header(app, &login, max_age)]);
        }
        Err(refused) => {
            let status = match refused.code {
                "wrong_code" => 401,
                "already_set_up" => 409,
                "waiting" => 429,
                "store_unavailable" => 503,
                _ => 400,
            };
            reply(request, status, &refused.to_json());
        }
    }
}

/// An invite's link: `GET` says whose it is while it works, and `POST` with `password` keeps their password, uses the
/// link up and signs them in. It's rate-limited like the public pages, and a change only comes from Sepia's own page.
fn invite_route(engine: &mut Engine<'_>, app: &App, mut request: Request, method: &Method, secret: &str) {
    let from = source(app, &request);
    if !sepia_engine::public::LIMITER.allow(&from) {
        return reply(request, 429, &json!({ "error": "too_many", "message": "Too many requests came from here just now.", "fix": "Wait a minute, then try again." }));
    }
    match *method {
        Method::Get => match sepia_engine::setup::open_invite(engine, secret) {
            Ok(found) => reply(request, 200, &found),
            Err(refused) => reply(request, refused.status, &refused.body),
        },
        Method::Post => {
            if !from_sepia(&request) {
                return reply(request, 403, &json!({ "error": "not_from_sepia", "message": "This has to come from Sepia's own page.", "fix": "Open the link you were sent." }));
            }
            let (password, full_name) = match body_of(&mut request) {
                Ok(body) => (body["password"].as_str().unwrap_or_default().to_string(), body["full_name"].as_str().unwrap_or_default().to_string()),
                Err(why) => return reply(request, 400, &why),
            };
            match sepia_engine::setup::accept_named_invite(engine, secret, &full_name, &password) {
                Ok((name, login)) => {
                    let max_age = i64::from(sepia_engine::actors::LOGIN_HOURS) * 3600;
                    reply_with(request, 200, &json!({ "signed_in": name }), vec![cookie_header(app, &login, max_age)]);
                }
                Err(refused) => reply(request, refused.status, &refused.body),
            }
        }
        _ => reply(request, 404, &json!({ "error": "not_found", "message": "There's no such route." })),
    }
}

/// Whether this is a system sending the browser back from signing in to it, such as Google.
pub(super) fn comes_back(method: &Method, url: &str) -> bool {
    *method == Method::Get && url.strip_prefix("/api/manager/sources/").and_then(|r| r.strip_suffix("/callback")).is_some_and(sepia_engine::signing_in::is_system)
}

/// Sends a browser that came back from another site to the same address again. It leaves Sepia's cookie out of a
/// request another site's page started, and sends it with one Sepia's own page starts, so this page only starts that
/// one. If there's still no sign-in then, there isn't one in this browser, and it's sent to sign in.
pub(super) fn come_back(request: Request, url: &str) {
    let query = request.url().split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
    if query.split('&').any(|p| p == "again=1") {
        let why = query_text("Your sign-in to Sepia had ended, so nothing was connected. Sign in, then start again.");
        return reply_with(request, 302, &json!({}), vec![header("Location", &format!("/?sign_in_problem={why}"))]);
    }
    let query: String = query
        .chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            c => c.to_string(),
        })
        .collect();
    let to = format!("{url}?again=1&amp;{query}");
    let page = format!("<!doctype html><meta charset=\"utf-8\"><title>Sepia</title><meta http-equiv=\"refresh\" content=\"0;url={to}\"><a href=\"{to}\">Sepia</a>");
    let headers = vec![
        header("Content-Type", "text/html; charset=utf-8"),
        // The address holds the code, so it's told to nobody, and the page runs and loads nothing.
        header("Referrer-Policy", "no-referrer"),
        header("Content-Security-Policy", "default-src 'none'; frame-ancestors 'none'"),
    ];
    send(request, Response::from_data(page), headers);
}
