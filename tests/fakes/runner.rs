//! Local HTTP fake fine-tuning runner for CI & guard tests.
//!
//! Implements the exact Fine-Tune Studio runner contract:
//! - `POST /jobs` -> records the uploaded dataset & params, returns `{ id, state: "done", progress: 1.0 }`
//! - `GET /jobs/{id}` -> returns `{ id, state: "done", progress: 1.0 }`
//! - `GET /jobs/{id}/artifact` -> returns `{ artifact: "adapter-<id>" }`
//! - `POST /serve` -> returns `{ url: serve_url, model: "<artifact>" }` pointing at a `FakeModel` endpoint
//!   so the in-engine eval harness can evaluate the trained model end to end with zero GPU cost.

#![allow(dead_code)]

use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use tiny_http::{Header, Method, Response, Server};

pub struct FakeRunner {
    pub port: u16,
    pub jobs_received: Arc<Mutex<Vec<Value>>>,
    pub served: Arc<Mutex<Vec<Value>>>,
    server: Arc<Server>,
    handle: Option<thread::JoinHandle<()>>,
}

impl FakeRunner {
    pub fn start(serve_url: String) -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("bind fake runner"));
        let port = server.server_addr().to_ip().unwrap().port();
        let jobs_received = Arc::new(Mutex::new(Vec::new()));
        let served = Arc::new(Mutex::new(Vec::new()));
        let srv = Arc::clone(&server);
        let jobs = Arc::clone(&jobs_received);
        let srvs = Arc::clone(&served);
        let seq = Arc::new(AtomicUsize::new(1));

        let handle = thread::spawn(move || {
            for mut req in srv.incoming_requests() {
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
                let method = req.method().clone();
                let url = req.url().to_string();

                let (status, reply) = match (method, url.as_str()) {
                    (Method::Post, "/jobs") => {
                        let id = format!("remote-{}", seq.fetch_add(1, Ordering::SeqCst));
                        jobs.lock().unwrap().push(parsed);
                        (200, json!({ "id": id, "state": "training", "progress": 0.5 }))
                    }
                    (Method::Get, path) if path.starts_with("/jobs/") && path.ends_with("/artifact") => {
                        let id = path.trim_start_matches("/jobs/").trim_end_matches("/artifact");
                        (200, json!({ "artifact": format!("lora-{id}") }))
                    }
                    (Method::Get, path) if path.starts_with("/jobs/") => {
                        let id = path.trim_start_matches("/jobs/");
                        (200, json!({ "id": id, "state": "done", "progress": 1.0 }))
                    }
                    (Method::Post, "/serve") => {
                        let artifact = parsed["artifact"].as_str().unwrap_or("lora-unknown").to_string();
                        srvs.lock().unwrap().push(parsed);
                        (200, json!({ "url": serve_url, "model": artifact }))
                    }
                    _ => (404, json!({ "error": "not_found" })),
                };

                let header = Header::from_bytes("Content-Type", "application/json").unwrap();
                let _ = req.respond(Response::from_string(reply.to_string()).with_status_code(status).with_header(header));
            }
        });

        Self { port, jobs_received, served, server, handle: Some(handle) }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn job_count(&self) -> usize {
        self.jobs_received.lock().unwrap().len()
    }
}

impl Drop for FakeRunner {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
