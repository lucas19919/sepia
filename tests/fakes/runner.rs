//! A local fine-tuning runner, for tests: `POST /jobs`, `GET /jobs/{id}`, `GET /jobs/{id}/artifact` and `POST /serve`.
//! Every job is done at once, and `/serve` points at a `FakeModel`.

#![allow(dead_code)]

#[path = "http_server.rs"]
mod http_server;

use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub struct FakeRunner {
    pub port: u16,
    pub jobs_received: Arc<Mutex<Vec<Value>>>,
    pub served: Arc<Mutex<Vec<Value>>>,
    _server: http_server::FakeServer,
}

impl FakeRunner {
    pub fn start(serve_url: String) -> Self {
        let jobs_received = Arc::new(Mutex::new(Vec::new()));
        let served = Arc::new(Mutex::new(Vec::new()));
        let jobs = Arc::clone(&jobs_received);
        let srvs = Arc::clone(&served);
        let seq = Arc::new(AtomicUsize::new(1));

        let server = http_server::FakeServer::start(move |req| {
            let parsed: Value = serde_json::from_str(&req.body).unwrap_or_else(|_| json!({}));
            let (status, reply) = match (req.method.as_str(), req.url.as_str()) {
                ("POST", "/jobs") => {
                    let id = format!("remote-{}", seq.fetch_add(1, Ordering::SeqCst));
                    jobs.lock().unwrap().push(parsed);
                    (200, json!({ "id": id, "state": "training", "progress": 0.5 }))
                }
                ("GET", path) if path.starts_with("/jobs/") && path.ends_with("/artifact") => {
                    let id = path.trim_start_matches("/jobs/").trim_end_matches("/artifact");
                    (200, json!({ "artifact": format!("lora-{id}") }))
                }
                ("GET", path) if path.starts_with("/jobs/") => {
                    let id = path.trim_start_matches("/jobs/");
                    (200, json!({ "id": id, "state": "done", "progress": 1.0 }))
                }
                ("POST", "/serve") => {
                    let artifact = parsed["artifact"].as_str().unwrap_or("lora-unknown").to_string();
                    srvs.lock().unwrap().push(parsed);
                    (200, json!({ "url": serve_url, "model": artifact }))
                }
                _ => (404, json!({ "error": "not_found" })),
            };
            (status, reply.to_string())
        });

        Self { port: server.port, jobs_received, served, _server: server }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn job_count(&self) -> usize {
        self.jobs_received.lock().unwrap().len()
    }
}
