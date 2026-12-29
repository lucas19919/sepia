//! A request that has been read whole, and the way to answer it.

use crate::client::Socket;
use crate::{HTTPVersion, Header, Method, Response};
use std::fmt;
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

/// What the connection does once a request is dealt with.
pub(crate) enum After {
    Next,
    Close,
}

/// A request's body, counted among the memory all bodies take for as long as it's kept.
pub(crate) struct Body {
    pub(crate) bytes: Vec<u8>,
    pub(crate) counted: usize,
    pub(crate) held: Arc<AtomicUsize>,
    read: usize,
}

impl Body {
    pub(crate) fn new(held: Arc<AtomicUsize>) -> Body {
        Body { bytes: Vec::new(), counted: 0, held, read: 0 }
    }
}

impl Read for Body {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let n = (&self.bytes[self.read..]).read(buffer)?;
        self.read += n;
        Ok(n)
    }
}

impl Drop for Body {
    fn drop(&mut self) {
        self.held.fetch_sub(self.counted, Ordering::SeqCst);
    }
}

/// A request. One that's dropped without an answer is answered with a 500.
pub struct Request {
    method: Method,
    path: String,
    version: HTTPVersion,
    headers: Vec<Header>,
    from: SocketAddr,
    body: Body,
    /// None once it's answered.
    socket: Option<Socket>,
    close: bool,
    done: Sender<After>,
}

impl Request {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(method: Method, path: String, version: HTTPVersion, headers: Vec<Header>, from: SocketAddr, body: Body, socket: Socket, close: bool, done: Sender<After>) -> Request {
        Request { method, path, version, headers, from, body, socket: Some(socket), close, done }
    }

    pub fn method(&self) -> &Method {
        &self.method
    }

    /// The path and query it asks for.
    pub fn url(&self) -> &str {
        &self.path
    }

    pub fn headers(&self) -> &[Header] {
        &self.headers
    }

    pub fn http_version(&self) -> &HTTPVersion {
        &self.version
    }

    /// How long the body is, however it was sent.
    pub fn body_length(&self) -> Option<usize> {
        Some(self.body.bytes.len())
    }

    /// The address it came from, which behind a proxy is the proxy's.
    pub fn remote_addr(&self) -> Option<&SocketAddr> {
        Some(&self.from)
    }

    /// The body, to read.
    pub fn as_reader(&mut self) -> &mut dyn Read {
        &mut self.body
    }

    /// The connection itself, for writing an answer piece by piece, status line and all. It's closed once this is
    /// dropped, since nobody else can tell what was written.
    pub fn into_writer(mut self) -> Box<dyn Write + Send + 'static> {
        let socket = self.socket.take().expect("a request is only ever answered once");
        Box::new(Writer { inner: BufWriter::new(socket), done: self.done.clone() })
    }

    /// Answers it. A client that has gone isn't an error.
    pub fn respond<R: Read>(mut self, response: Response<R>) -> io::Result<()> {
        self.answer(response)
    }

    fn answer<R: Read>(&mut self, response: Response<R>) -> io::Result<()> {
        let Some(socket) = self.socket.take() else { return Ok(()) };
        let mut writer = BufWriter::with_capacity(16 * 1024, socket);
        let only_headers = self.method == Method::Head;
        let written = response.raw_print(&mut writer, self.version.clone(), &self.headers, only_headers, self.close).and_then(|()| writer.flush());
        // An answer that was cut off can't be followed by another.
        let _ = self.done.send(if written.is_ok() { After::Next } else { After::Close });
        written.or_else(|e| match e.kind() {
            ErrorKind::BrokenPipe | ErrorKind::ConnectionAborted | ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset => Ok(()),
            _ => Err(e),
        })
    }
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Request({} {} from {})", self.method, self.path, self.from)
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        let _ = self.answer(Response::empty(500));
    }
}

/// See `Request::into_writer`.
struct Writer {
    inner: BufWriter<Socket>,
    done: Sender<After>,
}

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.inner.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.inner.flush();
        let _ = self.done.send(After::Close);
    }
}
