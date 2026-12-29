//! One connection: its requests are read one at a time, each whole and within limits, and the next only once the last
//! is answered. Where a request ends is never in doubt: one that leaves any is refused, and the connection closed.

use crate::request::{After, Body, Request};
use crate::{HTTPVersion, Header, Method, Response, StatusCode};
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a new connection may say nothing, and one that has asked before. A browser keeps its connections for five
/// minutes, and a proxy for two, so neither finds one closed that it meant to use.
const FIRST: Duration = Duration::from_secs(60);
const IDLE: Duration = Duration::from_secs(330);
/// How long the request line and headers may take, and how much they may be.
const HEAD: Duration = Duration::from_secs(30);
const LONGEST_HEAD: usize = 64 * 1024;
/// The longest body. Sepia's own limits, on what's in it, are smaller.
const LONGEST_BODY: u64 = 40 * 1024 * 1024;
/// How long a body may take: this, and a second for each so many bytes that have come.
const BODY: Duration = Duration::from_secs(30);
const SLOWEST: u64 = 32 * 1024;
/// The most memory all the longer bodies being read or answered may take together.
const MOST_HELD: usize = 256 * 1024 * 1024;
/// How long a client may take none of its answer.
const STUCK: Duration = Duration::from_secs(30);

/// The socket, which the thread reading requests and whoever answers one both hold.
#[derive(Clone)]
pub(crate) struct Socket(Arc<TcpStream>);

impl Read for Socket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buffer)
    }
}

impl Write for Socket {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (&*self.0).write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}

/// Why a request isn't taken: the status it's answered with, or none if there's nobody to answer.
struct Refused(Option<u16>);

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Refused {
        Refused(matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock).then_some(408))
    }
}

/// What a request starts with: its first line and headers.
struct Head {
    method: Method,
    path: String,
    version: HTTPVersion,
    headers: Vec<Header>,
}

/// Where a body ends.
enum Ends {
    After(u64),
    Chunked,
}

/// Reads a connection's requests and hands each to `take`, until the client goes, asks to close, or sends one that's
/// refused.
pub(crate) fn serve(socket: TcpStream, from: SocketAddr, held: &Arc<AtomicUsize>, take: impl Fn(Request)) {
    // An answer goes out in a few writes, and mustn't wait for the client to confirm the first before the next.
    let _ = socket.set_nodelay(true);
    let _ = socket.set_write_timeout(Some(STUCK));
    let mut reading = Reading { socket: Socket(Arc::new(socket)), buffer: vec![0; 8192], from: 0, to: 0 };
    let mut first = true;
    let refused = loop {
        let head = match reading.head(if first { FIRST } else { IDLE }) {
            Ok(Some(head)) => head,
            Ok(None) => break None,
            Err(Refused(status)) => break status,
        };
        first = false;
        let body = match reading.body(&head, held) {
            Ok(body) => body,
            Err(Refused(status)) => break status,
        };
        let close = closes(&head);
        let (done, answered) = channel();
        let Head { method, path, version, headers } = head;
        take(Request::new(method, path, version, headers, from, body, reading.socket.clone(), close, done));
        // The next one is only read once this one is answered.
        let after = answered.recv();
        if close || !matches!(after, Ok(After::Next)) {
            break None;
        }
    };
    if let Some(status) = refused {
        let mut writer = BufWriter::new(reading.socket.clone());
        let answer = Response::empty(StatusCode(status));
        let _ = answer.raw_print(&mut writer, HTTPVersion(1, 1), &[], false, true).and_then(|()| writer.flush());
    }
    reading.end();
}

/// Tells one connection too many to try again.
pub(crate) fn turn_away(socket: &TcpStream) {
    let _ = socket.set_write_timeout(Some(Duration::from_millis(100)));
    let _ = (&*socket).write_all(b"HTTP/1.1 503 Service Unavailable\r\nRetry-After: 5\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
}

fn values<'a>(headers: &'a [Header], name: &'static str) -> impl Iterator<Item = &'a str> {
    headers.iter().filter(move |h| h.field.equiv(name)).map(|h| h.value.as_str().trim())
}

/// Whether the connection ends with this request: the client said so, or it speaks HTTP/1.0.
fn closes(head: &Head) -> bool {
    let asked = values(&head.headers, "Connection").any(|v| v.split(',').any(|v| v.trim().eq_ignore_ascii_case("close")));
    asked || head.version == HTTPVersion(1, 0)
}

/// Where the body ends. Anything two programs could read differently is refused, since a proxy in front may have
/// read it the other way, and then what's left of one person's request would be taken for the start of another's.
fn ends(head: &Head) -> Result<Ends, Refused> {
    let encodings: Vec<&str> = values(&head.headers, "Transfer-Encoding").collect();
    let lengths: Vec<&str> = values(&head.headers, "Content-Length").collect();
    if !encodings.is_empty() {
        if !lengths.is_empty() || head.version == HTTPVersion(1, 0) {
            return Err(Refused(Some(400)));
        }
        return if encodings.len() == 1 && encodings[0].eq_ignore_ascii_case("chunked") { Ok(Ends::Chunked) } else { Err(Refused(Some(501))) };
    }
    let Some(length) = lengths.first() else { return Ok(Ends::After(0)) };
    if lengths.iter().any(|l| l != length) || length.is_empty() || !length.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Refused(Some(400)));
    }
    // More digits than a number holds is too long, whatever it is.
    match length.parse::<u64>() {
        Ok(length) if length <= LONGEST_BODY => Ok(Ends::After(length)),
        _ => Err(Refused(Some(413))),
    }
}

/// The reading side of a connection, with what has come and isn't used yet.
struct Reading {
    socket: Socket,
    buffer: Vec<u8>,
    from: usize,
    to: usize,
}

impl Reading {
    /// Makes sure there's a byte to use, waiting until `until`. False if the client has sent its last.
    fn fill(&mut self, until: Instant) -> io::Result<bool> {
        while self.from == self.to {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(ErrorKind::TimedOut.into());
            }
            self.socket.0.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
            match self.socket.read(&mut self.buffer) {
                Ok(0) => return Ok(false),
                Ok(n) => (self.from, self.to) = (0, n),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    fn byte(&mut self, until: Instant) -> Result<u8, Refused> {
        if !self.fill(until)? {
            return Err(Refused(None));
        }
        self.from += 1;
        Ok(self.buffer[self.from - 1])
    }

    /// One line without its end, of at most `most` bytes, all of them ASCII and none a control character but a tab.
    fn line(&mut self, most: usize, until: Instant) -> Result<String, Refused> {
        let mut line = String::new();
        loop {
            match self.byte(until)? {
                b'\r' => return if self.byte(until)? == b'\n' { Ok(line) } else { Err(Refused(Some(400))) },
                b @ (b'\t' | b' '..=b'~') => line.push(b as char),
                _ => return Err(Refused(Some(400))),
            }
            if line.len() > most {
                return Err(Refused(Some(431)));
            }
        }
    }

    /// The next request's first line and headers, or none if the client is done.
    fn head(&mut self, wait: Duration) -> Result<Option<Head>, Refused> {
        // Nobody is told off for a connection they opened, or kept, and didn't use.
        if !self.fill(Instant::now() + wait).unwrap_or(false) {
            return Ok(None);
        }
        let until = Instant::now() + HEAD;
        let mut left = LONGEST_HEAD;
        let mut line = self.line(left, until)?;
        // Some clients end a body with one line end too many.
        if line.is_empty() {
            line = self.line(left, until)?;
        }
        left -= line.len();
        let parts: Vec<&str> = line.split(' ').collect();
        let [method, path, version] = parts[..] else { return Err(Refused(Some(400))) };
        if method.is_empty() || path.is_empty() {
            return Err(Refused(Some(400)));
        }
        let version = match version {
            "HTTP/1.1" => HTTPVersion(1, 1),
            "HTTP/1.0" => HTTPVersion(1, 0),
            v => return Err(Refused(Some(if v.starts_with("HTTP/") { 505 } else { 400 }))),
        };
        let mut head = Head { method: method.parse().map_err(|()| Refused(Some(400)))?, path: path.to_string(), version, headers: Vec::new() };
        loop {
            let line = self.line(left, until)?;
            if line.is_empty() {
                return Ok(Some(head));
            }
            // A header with a name of one letter still counts for something, so a great many are too much.
            left = left.saturating_sub(line.len() + 32);
            // A line that starts with a space would be the last header's, which nobody has sent for years.
            head.headers.push(Header::from_str(&line).ok().filter(|h| !h.field.as_str().is_empty()).ok_or(Refused(Some(400)))?);
        }
    }

    fn body(&mut self, head: &Head, held: &Arc<AtomicUsize>) -> Result<Body, Refused> {
        let ends = ends(head)?;
        let mut body = Body::new(held.clone());
        if matches!(ends, Ends::After(0)) {
            return Ok(body);
        }
        match values(&head.headers, "Expect").next() {
            None => {}
            Some(v) if v.eq_ignore_ascii_case("100-continue") => self.socket.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?,
            Some(_) => return Err(Refused(Some(417))),
        }
        let started = Instant::now();
        match ends {
            Ends::After(length) => self.some(&mut body, length, started)?,
            Ends::Chunked => loop {
                let line = self.line(256, started + BODY + allowed(&body))?;
                let size = line.split(';').next().unwrap_or_default().trim_end();
                if size.is_empty() || !size.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Refused(Some(400)));
                }
                let size = u64::from_str_radix(size, 16).ok().filter(|s| *s <= LONGEST_BODY - body.bytes.len() as u64).ok_or(Refused(Some(413)))?;
                if size == 0 {
                    break;
                }
                self.some(&mut body, size, started)?;
                let until = started + BODY + allowed(&body);
                if self.byte(until)? != b'\r' || self.byte(until)? != b'\n' {
                    return Err(Refused(Some(400)));
                }
            },
        }
        if matches!(ends, Ends::Chunked) {
            // Headers may follow the last chunk. Nothing here uses them.
            let mut left = LONGEST_HEAD;
            let until = Instant::now() + HEAD;
            loop {
                let line = self.line(left, until)?;
                if line.is_empty() {
                    break;
                }
                left = left.saturating_sub(line.len() + 32);
            }
        }
        Ok(body)
    }

    /// Adds the next `length` bytes to the body. Memory is only taken for what has come, never for what's promised.
    fn some(&mut self, body: &mut Body, mut length: u64, started: Instant) -> Result<(), Refused> {
        while length > 0 {
            if !self.fill(started + BODY + allowed(body))? {
                return Err(Refused(None));
            }
            let n = (self.to - self.from).min(usize::try_from(length).unwrap_or(usize::MAX));
            if !body.add(&self.buffer[self.from..self.from + n]) {
                return Err(Refused(Some(503)));
            }
            self.from += n;
            length -= n as u64;
        }
        Ok(())
    }

    /// Closes the connection. A client that's still sending is read from for a moment first, because closing on it
    /// would take back the answer it hasn't read yet.
    fn end(mut self) {
        let _ = self.socket.0.shutdown(Shutdown::Write);
        let until = Instant::now() + Duration::from_secs(2);
        for _ in 0..512 {
            self.from = self.to;
            if !self.fill(until).unwrap_or(false) {
                break;
            }
        }
        let _ = self.socket.0.shutdown(Shutdown::Both);
    }
}

/// How much longer a body may take for what has come of it.
fn allowed(body: &Body) -> Duration {
    Duration::from_secs(body.bytes.len() as u64 / SLOWEST)
}

impl Body {
    /// Adds bytes, unless the bodies held together are too much already.
    fn add(&mut self, bytes: &[u8]) -> bool {
        self.bytes.extend_from_slice(bytes);
        let more = self.bytes.capacity().saturating_sub(self.counted);
        // Short bodies aren't counted, so a few long ones can't keep everyone else from asking.
        if self.bytes.len() <= 64 * 1024 || more == 0 {
            return true;
        }
        self.counted += more;
        self.held.fetch_add(more, Ordering::SeqCst) + more <= MOST_HELD
    }
}
