//! What a connection may and may not do, against a running server.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiny_http::{Response, Server};

/// A server that answers every request with its method, path and body, and says which came.
fn echo() -> u16 {
    let server = Arc::new(Server::http("127.0.0.1:0").unwrap());
    let port = server.server_addr().to_ip().unwrap().port();
    for _ in 0..2 {
        let server = server.clone();
        std::thread::spawn(move || {
            for mut request in server.incoming_requests() {
                let mut body = String::new();
                // `/unread` is answered without looking at its body, as a request nobody may make is.
                if request.url() != "/unread" {
                    request.as_reader().read_to_string(&mut body).unwrap();
                }
                let text = format!("[{} {} {body}]", request.method(), request.url());
                request.respond(Response::from_string(text)).unwrap();
            }
        });
    }
    port
}

fn open(port: u16) -> TcpStream {
    let socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    socket
}

/// Everything the server says to `sent`, until it closes the connection.
fn said(port: u16, sent: &str) -> String {
    let mut socket = open(port);
    socket.write_all(sent.as_bytes()).unwrap();
    let _ = socket.shutdown(Shutdown::Write);
    let mut all = Vec::new();
    let _ = socket.read_to_end(&mut all);
    String::from_utf8(all).unwrap()
}

fn status(answer: &str) -> &str {
    answer.split(' ').nth(1).unwrap_or("none")
}

#[test]
fn requests_on_one_connection_are_answered_in_turn() {
    let port = echo();
    let all = said(port, "POST /a HTTP/1.1\r\nContent-Length: 3\r\n\r\none\r\nGET /b HTTP/1.1\r\n\r\nPOST /c HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3;x=y\r\ntwo\r\n5\r\nthree\r\n0\r\nLater: yes\r\n\r\nGET /d HTTP/1.1\r\nConnection: close\r\n\r\nGET /e HTTP/1.1\r\n\r\n");
    let answers: Vec<&str> = all.split('[').skip(1).filter_map(|a| a.split(']').next()).collect();
    assert_eq!(answers, ["POST /a one", "GET /b ", "POST /c twothree", "GET /d "], "{all}");
    assert_eq!(all.matches("Connection: close").count(), 1, "{all}");
}

#[test]
fn what_nobody_read_of_a_request_is_never_taken_for_the_next() {
    let port = echo();
    let inside = "GET /smuggled HTTP/1.1\r\n\r\n";
    for body in [
        format!("Content-Length: {}\r\n\r\n{inside}", inside.len()),
        format!("Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{inside}\r\n0\r\n\r\n", inside.len()),
        format!("Content-Length: 2000\r\n\r\n{}{inside}", "x".repeat(2000 - inside.len())),
    ] {
        let all = said(port, &format!("POST /unread HTTP/1.1\r\n{body}GET /next HTTP/1.1\r\n\r\n"));
        assert!(all.contains("[POST /unread ]") && all.contains("[GET /next ]") && !all.contains("[GET /smuggled"), "{all}");
    }
}

#[test]
fn a_request_two_programs_could_read_differently_is_refused_and_ends_the_connection() {
    let port = echo();
    let next = "0\r\n\r\nGET /next HTTP/1.1\r\n\r\n";
    for (headers, answer) in [
        ("Content-Length: 5\r\nTransfer-Encoding: chunked\r\n", "400"),
        ("Content-Length: 5\r\nContent-Length: 6\r\n", "400"),
        ("Content-Length: +5\r\n", "400"),
        ("Content-Length: 5, 5\r\n", "400"),
        ("Content-Length: five\r\n", "400"),
        ("Content-Length:\r\n", "400"),
        ("Content-Length: 99999999999999999999999\r\n", "413"),
        ("Transfer-Encoding: gzip, chunked\r\n", "501"),
        ("Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n", "501"),
        (" Transfer-Encoding: chunked\r\n", "400"),
        ("X: y\r\n Transfer-Encoding: chunked\r\n", "400"),
        ("Transfer-Encoding : chunked\r\n", "400"),
        ("X: y\nTransfer-Encoding: chunked\r\n", "400"),
        ("Expect: something\r\nContent-Length: 5\r\n", "417"),
    ] {
        let all = said(port, &format!("POST /a HTTP/1.1\r\n{headers}\r\n{next}"));
        assert_eq!(status(&all), answer, "{headers:?}: {all}");
        assert!(all.contains("Connection: close") && !all.contains('['), "{headers:?}: {all}");
    }
    for (first, answer) in [("GET /a", "400"), ("GET /a b HTTP/1.1", "400"), ("GET /a HTTP/2.0", "505"), ("GET /\u{e9} HTTP/1.1", "400")] {
        assert_eq!(status(&said(port, &format!("{first}\r\n\r\n"))), answer, "{first}");
    }
    for chunk in ["-1\r\n", "\r\n", "0x5\r\nhello\r\n", "5\r\nhello!\r\n", "ffffffffffffffffff\r\n", "fffffff\r\n"] {
        let all = said(port, &format!("POST /a HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n{chunk}{next}"));
        assert!(matches!(status(&all), "400" | "413") && !all.contains('['), "{chunk:?}: {all}");
    }
}

#[test]
fn a_promise_of_a_great_deal_takes_no_memory_and_too_much_is_refused() {
    let port = echo();
    // It used to end the whole program.
    assert_eq!(status(&said(port, "POST /unread HTTP/1.1\r\nContent-Length: 18446744073709551615\r\n\r\n")), "413");
    assert_eq!(status(&said(port, "POST /a HTTP/1.1\r\nContent-Length: 41943041\r\n\r\n")), "413");
    assert_eq!(status(&said(port, &format!("GET /a HTTP/1.1\r\nX: {}\r\n\r\n", "y".repeat(70_000)))), "431");
    assert_eq!(status(&said(port, &format!("GET /a HTTP/1.1\r\n{}\r\n", "X: y\r\n".repeat(3000)))), "431");
    // One that's cut short was never a request.
    assert_eq!(said(port, "POST /a HTTP/1.1\r\nContent-Length: 10\r\n\r\nfive"), "");
    // A large one arrives whole.
    let long = "z".repeat(3_000_000);
    let all = said(port, &format!("POST /a HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: {}\r\n\r\n{long}", long.len()));
    assert!(all.starts_with("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK") && all.len() > 3_000_000, "{}", &all[..200.min(all.len())]);
}

#[test]
fn slow_and_silent_connections_hold_up_nobody_else() {
    let port = echo();
    // Far more than there are threads answering: some say nothing, and some never finish what they began.
    let held: Vec<TcpStream> = (0..60)
        .map(|n| {
            let mut socket = open(port);
            socket.write_all(["", "GET /slow HT", "POST /slow HTTP/1.1\r\nContent-Length: 500000\r\n\r\nsome of it"][n % 3].as_bytes()).unwrap();
            socket
        })
        .collect();
    let started = Instant::now();
    for _ in 0..20 {
        assert!(said(port, "GET /quick HTTP/1.1\r\nConnection: close\r\n\r\n").contains("[GET /quick ]"));
    }
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    drop(held);
}

#[test]
fn connections_that_come_together_are_each_answered_while_all_stay_open() {
    let port = echo();
    for _ in 0..30 {
        let mut together: Vec<TcpStream> = (0..8).map(|_| open(port)).collect();
        for socket in &mut together {
            socket.write_all(b"GET /a HTTP/1.1\r\n\r\n").unwrap();
        }
        for socket in &mut together {
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut some = [0; 512];
            let n = socket.read(&mut some).expect("each is answered, though the others are still open");
            assert!(some[..n].starts_with(b"HTTP/1.1 200"));
        }
    }
}

#[test]
fn a_connection_too_many_is_told_to_try_again_and_there_is_room_once_others_close() {
    let port = echo();
    let held: Vec<TcpStream> = (0..1024).map(|_| open(port)).collect();
    let answer = said(port, "GET /a HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert!(answer.is_empty() || status(&answer) == "503", "{answer}");
    drop(held);
    let started = Instant::now();
    while !said(port, "GET /a HTTP/1.1\r\nConnection: close\r\n\r\n").contains("[GET /a ]") {
        assert!(started.elapsed() < Duration::from_secs(10), "there's still no room");
        std::thread::sleep(Duration::from_millis(50));
    }
}
