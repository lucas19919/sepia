//! The store's connections, lent to one request at a time. A file of the app's own and an open live-update stream hold
//! none.

use postgres::Client;
use sepia_engine::live::Live;
use sepia_engine::{Engine, connect_store};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How long a connection may go unused before it's tried with a limit on the wait.
const QUIET: Duration = Duration::from_secs(30);

pub(super) struct DbPool {
    store: String,
    /// Each with when it was last used.
    idle: Mutex<Vec<(Client, Instant)>>,
    permits: Arc<Semaphore>,
}

pub(super) struct PooledClient {
    pool: Arc<DbPool>,
    client: Option<Client>,
    _permit: OwnedSemaphorePermit,
}

impl PooledClient {
    pub(super) fn take(&mut self) -> Client {
        self.client.take().expect("a connection is taken once")
    }

    pub(super) fn put_back(self, client: Client) {
        if !client.is_closed() {
            self.pool.idle.lock().unwrap_or_else(|p| p.into_inner()).push((client, Instant::now()));
        }
    }
}

impl DbPool {
    pub(super) fn new(store: String, most: usize) -> Arc<Self> {
        Arc::new(Self { store, idle: Mutex::new(Vec::new()), permits: Arc::new(Semaphore::new(most.max(1))) })
    }

    /// A connection that works, once one is free. It asks which model the store was last loaded with and moves `live`
    /// to it, so no request is answered with an older model's levels, and the same question finds a broken connection.
    pub(super) async fn checkout(self: &Arc<Self>, live: &'static Live) -> Result<PooledClient, String> {
        let permit = self.permits.clone().acquire_owned().await.map_err(|e| e.to_string())?;
        let pool = self.clone();
        tokio::task::spawn_blocking(move || {
            loop {
                let Some((mut client, used)) = pool.idle.lock().unwrap_or_else(|p| p.into_inner()).pop() else { break };
                let answers = !client.is_closed() && (used.elapsed() < QUIET || client.is_valid(Duration::from_secs(5)).is_ok());
                if answers && live.catch_up(&mut client) {
                    return Ok(PooledClient { pool, client: Some(client), _permit: permit });
                }
            }
            let mut client = connect_store(&pool.store).map_err(|e| e.to_string())?;
            Engine::configure_client(&mut client).map_err(|e| e.to_string())?;
            live.catch_up(&mut client);
            Ok(PooledClient { pool, client: Some(client), _permit: permit })
        })
        .await
        .map_err(|e| e.to_string())?
    }
}
