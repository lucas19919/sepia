//! Mail on this server: Sepia runs Stalwart for the firm's own domain. It meets `mailbox` through
//! the `Provisioner`, makes the domain's DKIM key, and checks DNS and reverse DNS live, naming the record to fix and
//! quoting nothing secret. Mail goes out directly, or through a relay whose key is checked by signing in, sealed and
//! never shown again. Inviting a person makes their mailbox, and deactivating them suspends it and stops their app
//! passwords. Shared and personal mailboxes are read as the master user, each thread at its mailbox's level, held for
//! its readers when it's a person's own or names the roles that read it. The worker tells `sepia_events` what it filed,
//! and indexes the attachments.
//!
//! The guard, here:
//! - someone without a shared mailbox's role or clearance can't see it, its threads, or how many there are;
//! - a deactivated person's mailbox is suspended and their app passwords stop working;
//! - an agent or an AI can't turn the server on, change the relay or make app passwords;
//! - no secret appears in any answer, error or audit row;
//! - the DNS and reverse DNS checks name the record to fix and quote nothing secret.
//!
//! Each runs on crm and on maritime, against a fake Stalwart management API, a fake DNS server, a fake relay and the
//! JMAP fake in tests/fakes/jmap.py. Rosa and Fiona have the role `model`; Clara is at internal with no role; Paul is at
//! public. Needs the containers from `docker compose up` in `deploy/`.

use crate::apps::{CRM_CUSTOMERS, World};
use crate::email::{Stalwart as Jmap, mailbox_read, round, with_email};
use base64::Engine as _;
use postgres::fallible_iterator::FallibleIterator;
use sepia_engine::{Actor, Engine, build, directory, managed, settings};
use sepia_engine::managed::mail;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, UdpSocket};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// The relay key the fake relay takes, and one it refuses.
const RELAY_KEY: &str = "pm-relay-key-good-7731";
const WRONG_RELAY_KEY: &str = "pm-relay-key-wrong-2260";
/// A TXT record at the domain that isn't Sepia's, which no check may quote.
const OTHER_TXT: &str = "site-verification=VERIFY-ME-90210";

// ---------- The fakes, one of each for every test, since where they are is set where Sepia runs ----------

#[derive(Default)]
struct Admin {
    principals: HashMap<String, Value>,
    dkim: Vec<String>,
    settings: Vec<Value>,
    authorization: Option<String>,
}

#[derive(Default)]
struct Dns {
    records: HashMap<(String, u16), Vec<String>>,
}

pub(crate) struct Fakes {
    admin: Arc<Mutex<Admin>>,
    dns: Arc<Mutex<Dns>>,
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Stalwart's management API, as much of it as Sepia calls: principals, DKIM, the DNS records it says a domain needs,
/// and settings. Any Basic login is taken; the one it was given is kept, to look for it where it mustn't be.
fn admin_api(state: Arc<Mutex<Admin>>) -> u16 {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    std::thread::spawn(move || {
        for mut request in server.incoming_requests() {
            let mut body = String::new();
            let _ = request.as_reader().read_to_string(&mut body);
            let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let url = request.url().to_string();
            let path = url.split('?').next().unwrap_or_default().to_string();
            let method = request.method().to_string();
            let mut s = state.lock().unwrap();
            if let Some(auth) = request.headers().iter().find(|h| h.field.equiv("Authorization")) {
                s.authorization = Some(auth.value.to_string());
            }
            let answer = match (method.as_str(), path.as_str()) {
                ("GET", "/api/principal") => json!({ "data": { "items": [], "total": s.principals.len() } }),
                ("POST", "/api/principal") => {
                    let name = body["name"].as_str().unwrap_or_default().to_string();
                    if s.principals.contains_key(&name) {
                        json!({ "error": "fieldAlreadyExists" })
                    } else {
                        s.principals.insert(name, body.clone());
                        json!({ "data": 1 })
                    }
                }
                ("POST", "/api/dkim") => {
                    let domain = body["domain"].as_str().unwrap_or_default().to_string();
                    s.dkim.push(domain);
                    json!({ "data": null })
                }
                ("POST", "/api/settings") => {
                    s.settings.push(body.clone());
                    json!({ "data": null })
                }
                ("GET", "/api/reload") => json!({ "data": {} }),
                (_, p) if p.starts_with("/api/dns/records/") => {
                    let domain = decoded(&p["/api/dns/records/".len()..]);
                    json!({ "data": [
                        { "type": "MX", "name": format!("{domain}."), "content": format!("10 mail.{domain}.") },
                        { "type": "TXT", "name": format!("{domain}."), "content": "v=spf1 mx ra=postmaster -all" },
                        { "type": "TXT", "name": format!("sepia2026._domainkey.{domain}."), "content": "v=DKIM1; k=rsa; h=sha256; p=MIIBIjANBgkqFAKEKEY" },
                        { "type": "TXT", "name": format!("_dmarc.{domain}."), "content": format!("v=DMARC1; p=reject; rua=mailto:postmaster@{domain}") },
                    ] })
                }
                ("GET", p) if p.starts_with("/api/principal/") => {
                    let name = decoded(&p["/api/principal/".len()..]);
                    match s.principals.get(&name) {
                        Some(found) => json!({ "data": found }),
                        None => json!({ "error": "notFound" }),
                    }
                }
                ("PATCH", p) if p.starts_with("/api/principal/") => {
                    let name = decoded(&p["/api/principal/".len()..]);
                    match s.principals.get_mut(&name) {
                        None => json!({ "error": "notFound" }),
                        Some(found) => {
                            for change in body.as_array().into_iter().flatten() {
                                let field = change["field"].as_str().unwrap_or_default().to_string();
                                let value = change["value"].clone();
                                match change["action"].as_str() {
                                    Some("set") => found[&field] = value,
                                    Some("addItem") => {
                                        if !found[&field].is_array() {
                                            found[&field] = json!([]);
                                        }
                                        found[&field].as_array_mut().unwrap().push(value);
                                    }
                                    Some("removeItem") => {
                                        if let Some(items) = found[&field].as_array_mut() {
                                            items.retain(|i| *i != value);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            json!({ "data": null })
                        }
                    }
                }
                _ => {
                    drop(s);
                    let _ = request.respond(tiny_http::Response::from_string("{}").with_status_code(404));
                    continue;
                }
            };
            drop(s);
            let header = tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap();
            let _ = request.respond(tiny_http::Response::from_string(answer.to_string()).with_header(header));
        }
    });
    port
}

fn labels(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in name.trim_end_matches('.').split('.').filter(|l| !l.is_empty()) {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out
}

fn rdata(kind: u16, text: &str) -> Vec<u8> {
    match kind {
        1 => text.parse::<std::net::Ipv4Addr>().map(|ip| ip.octets().to_vec()).unwrap_or_default(),
        5 | 12 => labels(text),
        15 => {
            let (pref, host) = text.split_once(' ').unwrap_or(("10", text));
            let mut out = pref.parse::<u16>().unwrap_or(10).to_be_bytes().to_vec();
            out.extend(labels(host));
            out
        }
        16 => {
            let mut out = Vec::new();
            for chunk in text.as_bytes().chunks(255) {
                out.push(chunk.len() as u8);
                out.extend_from_slice(chunk);
            }
            out
        }
        _ => Vec::new(),
    }
}

/// A DNS server that answers from its records, and says a name it has none for isn't there.
fn dns_server(state: Arc<Mutex<Dns>>) -> u16 {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok((n, from)) = socket.recv_from(&mut buf) {
            let msg = &buf[..n];
            if n < 12 {
                continue;
            }
            let mut at = 12;
            let mut parts = Vec::new();
            while at < n && msg[at] != 0 {
                let len = msg[at] as usize;
                parts.push(String::from_utf8_lossy(&msg[at + 1..at + 1 + len]).to_ascii_lowercase());
                at += 1 + len;
            }
            let end = at + 1;
            let kind = u16::from_be_bytes([msg[end], msg[end + 1]]);
            let question = &msg[12..end + 4];
            let name = parts.join(".");
            let s = state.lock().unwrap();
            let known = s.records.keys().any(|(n, _)| *n == name);
            let found = s.records.get(&(name.clone(), kind)).cloned().unwrap_or_default();
            drop(s);
            let mut reply = msg[..2].to_vec();
            reply.extend_from_slice(&[0x81, if known { 0x80 } else { 0x83 }]);
            reply.extend_from_slice(&[0, 1]);
            reply.extend_from_slice(&(found.len() as u16).to_be_bytes());
            reply.extend_from_slice(&[0, 0, 0, 0]);
            reply.extend_from_slice(question);
            for text in &found {
                let data = rdata(kind, text);
                reply.extend_from_slice(&[0xC0, 0x0C]);
                reply.extend_from_slice(&kind.to_be_bytes());
                reply.extend_from_slice(&[0, 1, 0, 0, 0, 60]);
                reply.extend_from_slice(&(data.len() as u16).to_be_bytes());
                reply.extend_from_slice(&data);
            }
            let _ = socket.send_to(&reply, from);
        }
    });
    port
}

/// A relay's SMTP, without TLS, that takes one key.
fn relay() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut out = stream.try_clone().unwrap();
                let _ = out.write_all(b"220 relay.test ready\r\n");
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    let reply: &[u8] = if line.starts_with("EHLO") {
                        b"250-relay.test\r\n250 AUTH PLAIN\r\n"
                    } else if let Some(plain) = line.strip_prefix("AUTH PLAIN ") {
                        let said = base64::engine::general_purpose::STANDARD.decode(plain.trim()).unwrap_or_default();
                        let said = String::from_utf8_lossy(&said).to_string();
                        if said.rsplit('\0').next() == Some(RELAY_KEY) { b"235 ok\r\n" } else { b"535 no\r\n" }
                    } else if line.starts_with("QUIT") {
                        let _ = out.write_all(b"221 bye\r\n");
                        break;
                    } else {
                        b"502 no\r\n"
                    };
                    let _ = out.write_all(reply);
                }
            });
        }
    });
    port
}

pub(crate) fn fakes() -> &'static Fakes {
    static FAKES: OnceLock<Fakes> = OnceLock::new();
    FAKES.get_or_init(|| {
        let admin = Arc::new(Mutex::new(Admin::default()));
        let dns = Arc::new(Mutex::new(Dns::default()));
        let (api, resolver, smtp) = (admin_api(admin.clone()), dns_server(dns.clone()), relay());
        // A port nothing listens on, so port 25 is blocked here. SAFETY: every suite that sets these sets them alike.
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        unsafe {
            std::env::set_var(sepia_gateway::sealed::KEY_ENV, crate::connect::TEST_KEY);
            std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
            std::env::set_var("SEPIA_MANAGED_STALWART_URL", format!("http://127.0.0.1:{api}"));
            std::env::set_var("SEPIA_DNS_RESOLVER", format!("127.0.0.1:{resolver}"));
            std::env::set_var("SEPIA_PORT25_PROBE", format!("127.0.0.1:{closed}"));
            std::env::set_var("SEPIA_MAIL_RELAY_HOST", format!("127.0.0.1:{smtp}"));
        }
        Fakes { admin, dns }
    })
}

pub(crate) fn set_dns(name: &str, kind: u16, values: &[&str]) {
    fakes().dns.lock().unwrap().records.insert((name.to_string(), kind), values.iter().map(|v| v.to_string()).collect());
}

pub(crate) fn principal(name: &str) -> Option<Value> {
    fakes().admin.lock().unwrap().principals.get(name).cloned()
}

fn app_secrets(address: &str) -> Vec<String> {
    principal(address).map(|p| p["secrets"].as_array().cloned().unwrap_or_default()).unwrap_or_default().iter().filter_map(|s| s.as_str().map(str::to_string)).filter(|s| s.starts_with("$app$")).collect()
}

fn records(found: &Value) -> Vec<Value> {
    found["records"].as_array().cloned().unwrap_or_else(|| panic!("{found}"))
}

fn record<'a>(found: &'a [Value], kind: &str, name: &str) -> &'a Value {
    found.iter().find(|r| r["type"] == kind && r["name"] == name).unwrap_or_else(|| panic!("no {kind} {name} in {found:?}"))
}

fn thread_from(w: &World, correspondent: &str) -> String {
    let id: String = w.client().query_one("SELECT _id FROM objects.\"Email\" WHERE correspondent = $1", &[&correspondent]).unwrap_or_else(|e| panic!("no thread with {correspondent}: {e}")).get(0);
    format!("Email/{id}")
}

fn listed(answer: &Value) -> Vec<String> {
    answer["mailboxes"].as_array().unwrap_or_else(|| panic!("{answer}")).iter().map(|m| m["address"].as_str().unwrap_or_default().to_string()).collect()
}

fn ai(rosa: &Actor) -> Actor {
    let mut ask = rosa.clone();
    ask.via = Some("session:1".to_string());
    ask
}

fn mail_runs_on_this_server(model: &str, data: &str, crm_joins: Value, domain: &str, ip: &str) {
    let fakes = fakes();
    let mut w = World::new(model, data);
    let live = w.live_model();
    w.add_person("bot", "restricted", &live.ontology.compartments);
    w.client().execute("UPDATE sepia.actors SET kind = 'agent', role = 'model' WHERE id = 'bot'", &[]).unwrap();
    // Clara reads every compartment at internal, so only her level and her role keep a mailbox from her.
    w.client().execute("UPDATE sepia.actors SET compartments = $1 WHERE id = 'clara'", &[&live.ontology.compartments]).unwrap();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let (rosa, clara, bot) = (w.person(&mut e, "rosa"), w.person(&mut e, "clara"), w.person(&mut e, "bot"));
    let host = format!("mail.{domain}");
    let mut said = String::new();

    // An agent, Ask and an AI over MCP can't turn the server on; someone without Build can't even see it.
    let asked = json!({ "domain": domain, "ip": ip });
    for (who, through) in [(&bot, None), (&ai(&rosa), None), (&rosa, Some("mcp"))] {
        e.set_through(through);
        let no = mail::turn_on(&mut e, who, &asked);
        assert_eq!(no["error"], "signed_in_person_only", "{no}");
        let tool = e.call(who, "turn_on_mail_server", &json!({ "domain": domain }));
        assert!(tool.get("error").is_some(), "{tool}");
        e.set_through(None);
    }
    assert_eq!(mail::status(&mut e, &clara)["error"], "not_a_data_manager");
    assert!(mail::server(&mut w.client()).is_none(), "nothing was turned on");

    // Rosa, on Sepia's screens, turns it on: the domain and its DKIM key on the server, and a mailbox for each person.
    let on = mail::turn_on(&mut e, &rosa, &asked);
    assert_eq!(on["ok"], true, "{on}");
    said.push_str(&on.to_string());
    assert!(fakes.admin.lock().unwrap().dkim.contains(&domain.to_string()), "the DKIM key is made for the firm");
    assert!(principal(domain).is_some(), "the domain is on the server");
    for person in ["rosa", "fiona", "clara", "paul"] {
        let address = format!("{person}@{domain}");
        assert_eq!(principal(&address).unwrap_or_else(|| panic!("no mailbox for {person}"))["type"], "individual");
    }
    assert!(principal(&format!("bot@{domain}")).is_none(), "an agent gets no mailbox");
    let resource = mail::server(&mut w.client()).unwrap();
    assert_eq!((resource.capability.as_str(), resource.source.as_deref(), resource.state.as_str()), ("mailbox", Some("mailbox"), "running"));

    // DNS is checked live: each record that isn't right says which it is and what to set, and quotes nothing secret.
    set_dns(&host, 1, &[ip]);
    set_dns(domain, 15, &["10 mx.oldhost.example"]);
    set_dns(domain, 16, &["v=spf1 mx -all", OTHER_TXT]);
    set_dns(&format!("_dmarc.{domain}"), 16, &["v=DMARC1; p=none"]);
    let checked = mail::check_dns(&mut e, &rosa);
    said.push_str(&checked.to_string());
    let found = records(&checked);
    assert_eq!(record(&found, "A", &host)["state"], "found", "{checked}");
    let mx = record(&found, "MX", domain);
    assert_eq!(mx["state"], "wrong");
    assert!(mx["fix"].as_str().unwrap().contains("MX record") && mx["fix"].as_str().unwrap().contains(&host), "{mx}");
    assert_eq!(record(&found, "TXT", domain)["state"], "found", "SPF has mx: {checked}");
    let dkim = record(&found, "TXT", &format!("sepia2026._domainkey.{domain}"));
    assert_eq!(dkim["state"], "notyet");
    assert!(dkim["fix"].as_str().unwrap().contains(&format!("sepia2026._domainkey.{domain}")), "{dkim}");
    assert_eq!(record(&found, "TXT", &format!("_dmarc.{domain}"))["state"], "found");
    let ptr = record(&found, "PTR", ip);
    assert_eq!(ptr["state"], "wrong");
    assert!(ptr["fix"].as_str().unwrap().contains(&host) && ptr["fix"].as_str().unwrap().contains(ip), "{ptr}");
    assert_eq!((checked["port25"].as_str(), checked["suggest"].as_str()), (Some("blocked"), Some("relay")), "{checked}");
    assert_eq!(checked["blocklisted"], false, "{checked}");
    assert!(!checked.to_string().contains(OTHER_TXT), "no check quotes what it found but names and addresses");
    // The same checks, live, are the provisioner's probe.
    let probed = managed::probe(&mut e, &rosa, "stalwart", &json!({ "name": "mail" }));
    said.push_str(&probed.to_string());
    assert!(probed.to_string().contains(&format!("sepia2026._domainkey.{domain}")), "{probed}");
    // Reverse DNS set where the server is hosted, and the DKIM record added, are found.
    set_dns(&format!("{}.in-addr.arpa", ip.split('.').rev().collect::<Vec<_>>().join(".")), 12, &[&host]);
    set_dns(&format!("sepia2026._domainkey.{domain}"), 16, &["v=DKIM1; k=rsa; h=sha256; p=MIIBIjANBgkqFAKEKEY"]);
    let again = records(&mail::check_dns(&mut e, &rosa));
    assert_eq!((record(&again, "PTR", ip)["state"].as_str(), record(&again, "TXT", &format!("sepia2026._domainkey.{domain}"))["state"].as_str()), (Some("found"), Some("found")));

    // Choosing a relay is a person's own; its key is checked by signing in, sealed, and never shown again.
    for (who, through) in [(&bot, None), (&ai(&rosa), None), (&rosa, Some("mcp"))] {
        e.set_through(through);
        assert_eq!(mail::set_sending(&mut e, who, &json!({ "relay": "postmark", "key": RELAY_KEY }))["error"], "signed_in_person_only");
        assert!(e.call(who, "set_mail_sending", &json!({ "relay": null })).get("error").is_some());
        e.set_through(None);
    }
    let refused = mail::set_sending(&mut e, &rosa, &json!({ "relay": "postmark", "key": WRONG_RELAY_KEY }));
    assert_eq!(refused["error"], "relay_refused", "{refused}");
    said.push_str(&refused.to_string());
    let chosen = mail::set_sending(&mut e, &rosa, &json!({ "relay": "postmark", "key": RELAY_KEY }));
    assert_eq!((chosen["ok"].as_bool(), chosen["sealed"].as_bool()), (Some(true), Some(true)), "{chosen}");
    said.push_str(&chosen.to_string());
    let status = mail::status(&mut e, &rosa);
    assert_eq!((status["sending"].as_str(), status["relay"]["key"].as_str()), (Some("relay"), Some("sealed")), "{status}");
    said.push_str(&status.to_string());
    // The relay's own records join the check: SPF now needs its include, and its bounce record.
    let relayed = records(&mail::check_dns(&mut e, &rosa));
    let spf = record(&relayed, "TXT", domain);
    assert!(spf["state"] == "wrong" && spf["fix"].as_str().unwrap().contains("include:spf.mtasv.net"), "{spf}");
    assert_eq!(record(&relayed, "CNAME", &format!("pm-bounces.{domain}"))["state"], "notyet");
    // The test sends nothing: the server answers, the relay takes its key, and every mailbox is there.
    let tested = mail::test(&mut e, &rosa);
    let step = |name: &str| tested["steps"].as_array().unwrap().iter().find(|s| s["step"] == name).unwrap()["ok"].clone();
    assert_eq!((step("answers"), step("sending"), step("mailboxes"), step("dns")), (json!(true), json!(true), json!(true), json!(false)), "{tested}");

    // Shared mailboxes: finance is read by the role `model` at confidential, info by everyone cleared for internal.
    let finance = format!("finance@{domain}");
    let info = format!("info@{domain}");
    // An AI may add a new one, which holds no mail yet; changing one that's there is a person's own.
    e.set_through(Some("mcp"));
    let added = e.call(&rosa, "set_shared_mailbox", &json!({ "address": finance, "level": "confidential", "roles": ["model"] }));
    assert_eq!(added["ok"], true, "{added}");
    assert_eq!(e.call(&rosa, "set_shared_mailbox", &json!({ "address": finance, "level": "public", "roles": [] }))["error"], "signed_in_person_only");
    e.set_through(None);
    assert_eq!(mail::set_shared(&mut e, &clara, &json!({ "address": info, "level": "internal" }))["error"], "not_a_data_manager");
    assert_eq!(mail::set_shared(&mut e, &rosa, &json!({ "address": info, "level": "internal", "roles": [] }))["ok"], true);
    let members = |address: &str| principal(address).map(|p| p["members"].clone()).unwrap_or_default();
    assert_eq!(members(&finance), json!([format!("fiona@{domain}"), format!("rosa@{domain}")]), "finance's members are its readers");
    assert_eq!(members(&info), json!([format!("clara@{domain}"), format!("fiona@{domain}"), format!("rosa@{domain}")]), "info's are everyone cleared for internal");

    // Email reads every mailbox as the master user, after a person installs it.
    with_email(&w, crm_joins);
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    e.worker = Some(w.worker());
    let (rosa, clara, paul, bot) = (w.person(&mut e, "rosa"), w.person(&mut e, "clara"), w.person(&mut e, "paul"), w.person(&mut e, "bot"));
    let jmap = Jmap::start();
    jmap.receive(json!({ "account": finance, "from": "billing@vendor.example", "subject": "Invoice 4471", "text": "FINANCE-SAYS-4471", "message_id": "<f1@vendor.example>",
        "attachments": [{ "name": "remittance.txt", "type": "text/plain", "text": "FINANCE-ATTACHED-4471" }] }));
    jmap.receive(json!({ "account": info, "from": "visitor@outside.example", "subject": "Opening hours", "text": "INFO-SAYS-1", "message_id": "<i1@outside.example>" }));
    jmap.receive(json!({ "account": format!("clara@{domain}"), "from": "friend@home.example", "subject": "Lunch", "text": "CLARA-PRIVATE-1", "message_id": "<c1@home.example>" }));
    let login = format!("jmap://sepia-master:master-test-secret@127.0.0.1:{}?master=1&from=info%40{domain}", jmap.port);
    let env = [("SEPIA_SOURCE_MAILBOX_DSN", login.as_str()), ("SEPIA_ALLOW_LOCAL_SERVICES", "1"), (sepia_gateway::sealed::KEY_ENV, crate::connect::TEST_KEY)];
    let mut listen = w.client();
    listen.batch_execute("LISTEN sepia_events").unwrap();
    let read = mailbox_read(&round(&w, &env));
    assert_eq!(read["filed"].as_i64(), Some(3), "{read}");
    let mailboxes_read: Vec<String> = jmap.get("/_requests").iter().filter_map(|r| r["mailbox"].as_str().map(str::to_string)).collect();
    for address in [&finance, &info] {
        assert!(mailboxes_read.contains(address), "{address} wasn't read: {mailboxes_read:?}");
    }
    // What it filed is told on sepia_events, as P28's live updates hear it.
    let told: Vec<String> = listen.notifications().timeout_iter(Duration::from_secs(5)).iterator().filter_map(Result::ok).map(|n| n.payload().to_string()).collect();
    assert!(told.iter().any(|p| p.contains("records") && p.contains("Email")), "{told:?}");

    let (finance_thread, info_thread, clara_thread) = (thread_from(&w, "billing@vendor.example"), thread_from(&w, "visitor@outside.example"), thread_from(&w, "friend@home.example"));
    // Every generic read leaves a held thread out, for everyone: only info's is listed, and only to those cleared.
    assert_eq!(e.call(&rosa, "query", &json!({ "type": "Email" }))["total"], 1, "a held thread is in no list or count");
    assert_eq!(e.call(&clara, "query", &json!({ "type": "Email" }))["total"], 1);
    let pauls = e.call(&paul, "query", &json!({ "type": "Email" }));
    assert!(pauls["total"] == 0 || pauls["error"].is_string(), "Paul isn't cleared for internal: {pauls}");

    // Rosa reads finance's thread through the mailbox, but not Clara's own.
    let hers = e.call(&rosa, "mailboxes", &json!({}));
    let shown = listed(&hers);
    assert!(shown.contains(&finance) && shown.contains(&info) && shown.contains(&format!("rosa@{domain}")), "{hers}");
    assert!(!shown.contains(&format!("clara@{domain}")), "only its owner reads a personal mailbox: {hers}");
    let threads = e.call(&rosa, "mailboxes", &json!({ "address": finance }));
    assert_eq!(threads["threads"][0]["object"], finance_thread.as_str(), "{threads}");
    let opened = e.call(&rosa, "thread", &json!({ "object": finance_thread }));
    assert!(opened.to_string().contains("FINANCE-SAYS-4471"), "{opened}");
    assert_eq!(e.call(&rosa, "thread", &json!({ "object": clara_thread }))["error"], "not_found");

    // Clara has no role for finance: she sees neither it, nor its threads, nor how many there are.
    let hers = e.call(&clara, "mailboxes", &json!({}));
    let mut shown = listed(&hers);
    shown.sort();
    assert_eq!(shown, vec![format!("clara@{domain}"), info.clone()], "{hers}");
    let refused = e.call(&clara, "mailboxes", &json!({ "address": finance }));
    assert_eq!(refused["error"], "not_found", "{refused}");
    assert_eq!(refused["message"], e.call(&clara, "mailboxes", &json!({ "address": format!("nothing-here@{domain}") }))["message"], "naming it says no more than naming nothing");
    assert_eq!(e.call(&clara, "thread", &json!({ "object": finance_thread }))["error"], "not_found");
    assert!(e.call(&clara, "thread", &json!({ "object": clara_thread })).to_string().contains("CLARA-PRIVATE-1"), "her own she reads");
    let leaked = format!("{} {}", e.call(&clara, "query", &json!({ "type": "Email", "fields": ["subject"] })), e.call(&clara, "search_documents", &json!({ "query": "FINANCE-ATTACHED-4471" })));
    assert!(!leaked.contains("Invoice 4471") && !leaked.contains("FINANCE"), "{leaked}");
    // Paul isn't cleared for internal: info isn't his either.
    assert_eq!(e.call(&paul, "mailboxes", &json!({ "address": info }))["error"], "not_found");
    assert!(e.call(&paul, "thread", &json!({ "object": info_thread })).get("error").is_some());
    // An agent reads no personal mailbox.
    assert!(!listed(&e.call(&bot, "mailboxes", &json!({}))).iter().any(|a| a.starts_with("rosa@") || a.starts_with("clara@")));

    // Attachments are indexed, held as their thread is.
    let levels = live.ontology.levels.len() as i64;
    assert_eq!(w.count("SELECT count(*) FROM sepia.documents WHERE filename = 'remittance.txt'"), 1, "the attachment is indexed");
    assert_eq!(w.count("SELECT max(level)::bigint FROM sepia.documents WHERE filename = 'remittance.txt'"), levels, "and held from every search");

    // App passwords: made in Me, signed in, shown once. An agent, an AI or a token can't make one.
    for (who, through) in [(&bot, None), (&ai(&clara), None), (&clara, Some("api"))] {
        e.set_through(through);
        let (code, no) = mail::make_app_password(&mut e, who, &json!({ "name": "Phone" }));
        assert_eq!((code, no["error"].as_str()), (403, Some("signed_in_person_only")), "{no}");
        e.set_through(None);
    }
    let (code, made) = mail::make_app_password(&mut e, &clara, &json!({ "name": "Clara's phone" }));
    assert_eq!(code, 200, "{made}");
    let password = made["password"].as_str().unwrap().to_string();
    assert_eq!(app_secrets(&format!("clara@{domain}")).len(), 1, "the server has its hash");
    assert!(!app_secrets(&format!("clara@{domain}"))[0].contains(&password), "never the password itself");
    let me = mail::me(&mut e, &clara);
    assert_eq!(me["app_passwords"][0]["name"], "Clara's phone", "{me}");
    said.push_str(&me.to_string());

    // Deactivated, Clara's mailbox is suspended at once, and her app passwords stop working.
    directory::end_access(&mut e, "clara", true).unwrap();
    let suspended = principal(&format!("clara@{domain}")).unwrap();
    assert!(suspended["disabledPermissions"].as_array().is_some_and(|d| d.contains(&json!("authenticate"))), "{suspended}");
    assert!(app_secrets(&format!("clara@{domain}")).is_empty(), "her app passwords are gone from the server");
    assert_eq!(w.count("SELECT count(*) FROM sepia.mail_app_passwords WHERE owner = 'clara' AND revoked_at IS NULL"), 0);
    assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.managed_mailboxes WHERE address = 'clara@{domain}' AND state = 'suspended'")), 1);
    assert_eq!(members(&info), json!([format!("fiona@{domain}"), format!("rosa@{domain}")]), "and she reads no shared mailbox");
    // Her mailbox isn't read any more.
    jmap.receive(json!({ "account": format!("clara@{domain}"), "from": "friend@home.example", "subject": "Lunch again", "text": "CLARA-PRIVATE-2", "message_id": "<c2@home.example>" }));
    assert_eq!(mailbox_read(&round(&w, &env))["filed"].as_i64(), Some(0));

    // Inviting someone makes their mailbox.
    let added = settings::change(&mut e, &rosa, &json!({ "do": "add_person", "id": "nina", "level": "internal" }));
    assert!(added.get("error").is_none(), "{added}");
    assert!(principal(&format!("nina@{domain}")).is_some(), "an invited person has a mailbox");

    // No secret is in any answer, error or audit row: not the admin key, the master secret, the relay key or a password.
    let auth = fakes.admin.lock().unwrap().authorization.clone().unwrap();
    let admin_key = String::from_utf8(base64::engine::general_purpose::STANDARD.decode(auth.trim_start_matches("Basic ")).unwrap()).unwrap();
    let admin_key = admin_key.trim_start_matches("admin:").to_string();
    let (_, admin) = managed::admin(&mut e, "stalwart").unwrap();
    let master = admin.secret("master_secret").unwrap().expose().to_string();
    let audit: String = w.client().query_one("SELECT string_agg(row_to_json(a)::text, ' ') FROM sepia.audit a", &[]).unwrap().get(0);
    for secret in [admin_key.as_str(), master.as_str(), RELAY_KEY, WRONG_RELAY_KEY, password.as_str()] {
        assert!(secret.len() >= 12, "a secret to look for");
        assert!(!said.contains(secret), "a secret was in an answer");
        assert!(!audit.contains(secret), "a secret was in the audit log");
    }
    // The tools an AI has over MCP are refused or say nothing secret either.
    e.set_through(Some("mcp"));
    let over_mcp = format!("{}{}", e.call(&rosa, "mail_server_status", &json!({})), e.call(&rosa, "check_mail_dns", &json!({})));
    e.set_through(None);
    assert!(over_mcp.contains(domain) && !over_mcp.contains(&admin_key) && !over_mcp.contains(&master) && !over_mcp.contains(RELAY_KEY), "{over_mcp}");
    assert!(build::PEOPLE_ONLY.contains(&"turn_on_mail_server") && build::PEOPLE_ONLY.contains(&"set_mail_sending"));
}

#[test]
fn on_crm_mail_runs_on_this_server_follows_people_and_holds_each_mailbox_for_its_readers() {
    mail_runs_on_this_server("samples/crm", CRM_CUSTOMERS, json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }), "agentur.example", "203.0.113.10");
}

#[test]
fn on_maritime_mail_runs_on_this_server_follows_people_and_holds_each_mailbox_for_its_readers() {
    mail_runs_on_this_server("samples/maritime/model", "", json!({}), "reederei.example", "203.0.113.20");
}
