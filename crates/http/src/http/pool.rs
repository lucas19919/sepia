//! Bounded Postgres connection pool for the async Axum HTTP server.
//! Connections are checked out only while a blocking handler runs DB work, never held across static file serving or
//! idle SSE streams, and configured once (`Engine::configure_client`) when opened.

use postgres::Client;
use sepia_engine::{Engine, connect_store};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub(super) struct DbPool {
    store: String,
    idle: Mutex<Vec<Client>>,
    permits: Arc<Semaphore>,
}

pub(super) struct PooledClient {
    pool: Arc<DbPool>,
    client: Option<Client>,
    _permit: OwnedSemaphorePermit,
}

impl PooledClient {
    pub(super) fn take(&mut self) -> Client {
        self.client.take().expect("pooled client already taken")
    }

    pub(super) fn put_back(mut self, client: Client) {
        if !client.is_closed() {
            self.pool.idle.lock().unwrap_or_else(|p| p.into_inner()).push(client);
        }
        self.client = None;
    }
}

impl Drop for PooledClient {
    fn drop(&mut self) {
        if let Some(client) = self.client.take()
            && !client.is_closed()
        {
            self.pool.idle.lock().unwrap_or_else(|p| p.into_inner()).push(client);
        }
    }
}

impl DbPool {
    pub(super) fn new(store: String, max_size: usize) -> Arc<Self> {
        Arc::new(Self {
            store,
            idle: Mutex::new(Vec::new()),
            permits: Arc::new(Semaphore::new(max_size.max(1))),
        })
    }

    /// Acquires a permit asynchronously, then pops a live connection (or connects a new one) inside `spawn_blocking`.
    pub(super) async fn checkout(self: &Arc<Self>, _force_check: bool) -> Result<PooledClient, String> {
        let permit = self
            .permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| "pool closed".to_string())?;
        let pool = self.clone();
        tokio::task::spawn_blocking(move || {
            loop {
                let candidate = pool.idle.lock().unwrap_or_else(|p| p.into_inner()).pop();
                let Some(mut client) = candidate else { break };
                if !client.is_closed() && client.is_valid(Duration::from_secs(5)).is_ok() {
                    return Ok(PooledClient { pool, client: Some(client), _permit: permit });
                }
            }
            let mut client = connect_store(&pool.store).map_err(|e| e.to_string())?;
            Engine::configure_client(&mut client).map_err(|e| e.to_string())?;
            Ok(PooledClient { pool, client: Some(client), _permit: permit })
        })
        .await
        .map_err(|e| e.to_string())?
    }
}
