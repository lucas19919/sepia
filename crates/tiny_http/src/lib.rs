//! A small HTTP/1.1 server: `Server::http` listens, `recv_timeout` gives the next request, and `Request::respond`
//! answers it. Each connection has a thread of its own, which reads one request at a time, whole, before anyone sees
//! it. So a slow client only ever holds up itself.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub use common::{HTTPVersion, Header, HeaderField, Method, StatusCode};
pub use request::Request;
pub use response::Response;

mod client;
mod common;
mod request;
mod response;

/// The most connections open at once, live updates' among them. One more is told to try again and closed.
const MOST_CONNECTIONS: usize = 1024;

/// A server listening on an address, until it's dropped.
pub struct Server {
    waiting: Arc<Waiting>,
    stopping: Arc<AtomicBool>,
    address: SocketAddr,
}

/// The requests read and not taken yet: at most one for each connection. None sends whoever takes it away without one.
#[derive(Default)]
struct Waiting {
    requests: Mutex<VecDeque<Option<Request>>>,
    came: Condvar,
}

impl Waiting {
    fn requests(&self) -> MutexGuard<'_, VecDeque<Option<Request>>> {
        self.requests.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn add(&self, request: Option<Request>) {
        self.requests().push_back(request);
        self.came.notify_one();
    }
}

/// The address a server listens on.
#[derive(Debug, Clone)]
pub struct ListenAddr(SocketAddr);

impl ListenAddr {
    pub fn to_ip(self) -> Option<SocketAddr> {
        Some(self.0)
    }
}

impl Server {
    /// Listens on `address`.
    pub fn http(address: impl ToSocketAddrs) -> io::Result<Server> {
        let listener = TcpListener::bind(address)?;
        let address = listener.local_addr()?;
        let waiting = Arc::new(Waiting::default());
        let stopping = Arc::new(AtomicBool::new(false));
        let (into, stop) = (waiting.clone(), stopping.clone());
        std::thread::Builder::new().name("connections".to_string()).spawn(move || take_connections(&listener, &into, &stop))?;
        Ok(Server { waiting, stopping, address })
    }

    pub fn server_addr(&self) -> ListenAddr {
        ListenAddr(self.address)
    }

    /// The next request, waiting up to `most` for one.
    pub fn recv_timeout(&self, most: Duration) -> io::Result<Option<Request>> {
        let until = Instant::now() + most;
        let mut requests = self.waiting.requests();
        loop {
            if let Some(request) = requests.pop_front() {
                return Ok(request);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            requests = self.waiting.came.wait_timeout(requests, left).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
    }

    /// The next request, if one is there now.
    pub fn try_recv(&self) -> io::Result<Option<Request>> {
        Ok(self.waiting.requests().pop_front().flatten())
    }

    /// Every request, one after another, until `unblock`.
    pub fn incoming_requests(&self) -> impl Iterator<Item = Request> + '_ {
        std::iter::from_fn(|| {
            let mut requests = self.waiting.requests();
            loop {
                match requests.pop_front() {
                    Some(request) => return request,
                    None => requests = self.waiting.came.wait(requests).unwrap_or_else(|poisoned| poisoned.into_inner()),
                }
            }
        })
    }

    /// Ends one wait for a request, without one.
    pub fn unblock(&self) {
        self.waiting.add(None);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        // The thread taking connections looks whether to stop once it has taken one more.
        let _ = TcpStream::connect(self.address);
    }
}

/// Counts an open connection for as long as it's kept.
struct Open(Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn take_connections(listener: &TcpListener, waiting: &Arc<Waiting>, stopping: &AtomicBool) {
    let open = Arc::new(AtomicUsize::new(0));
    let held = Arc::new(AtomicUsize::new(0));
    loop {
        let taken = listener.accept();
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        let Ok((socket, from)) = taken else {
            // Such as too many open files. It passes once some are closed, so it's tried again rather than given up.
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let one = Open(open.clone());
        if open.fetch_add(1, Ordering::SeqCst) >= MOST_CONNECTIONS {
            client::turn_away(&socket);
            continue;
        }
        let (waiting, held) = (waiting.clone(), held.clone());
        // If there's no thread to be had, the socket and its count go with the closure, which closes the connection.
        let _ = std::thread::Builder::new().name("connection".to_string()).spawn(move || {
            client::serve(socket, from, &held, |request| waiting.add(Some(request)));
            drop(one);
        });
    }
}
