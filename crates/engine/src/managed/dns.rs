//! Looking up a firm's DNS live, for the mail server Sepia runs: the records the firm sets at its DNS
//! host (A, MX, SPF, DKIM, DMARC, autoconfig), the server's reverse DNS (PTR), and whether the server's address is on
//! a blocklist. Each check names the record and what to do about it, in Sepia's own words.
//!
//! It's a small resolver of its own over UDP, with TCP when an answer doesn't fit, because the records it reads (TXT,
//! MX and PTR) aren't what the system's own lookup gives. It asks the resolver in `SEPIA_DNS_RESOLVER` (an address,
//! with a port if it isn't 53), else the first in `/etc/resolv.conf`, else 1.1.1.1. What's asked is only a public name
//! and a record type, and nothing a lookup finds is ever quoted back but an address or a host's name: a TXT record's
//! text found where Sepia's should be is never repeated, so nothing a DNS host holds ends up in an answer or a log.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

/// Where the resolver is set, as `1.2.3.4` or `1.2.3.4:5353`.
pub const RESOLVER_ENV: &str = "SEPIA_DNS_RESOLVER";
/// How long one question waits for its answer.
const WAIT: Duration = Duration::from_secs(3);
/// The record types read.
pub const A: u16 = 1;
pub const CNAME: u16 = 5;
pub const PTR: u16 = 12;
pub const MX: u16 = 15;
pub const TXT: u16 = 16;
pub const AAAA: u16 = 28;

/// One record found, its data as text: an address, a host's name, `PREFERENCE HOST` for MX, or a TXT record's strings
/// joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub kind: u16,
    pub data: String,
}

/// What a question was answered with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The name has records of this type, or none (an empty list) though the name is there.
    Found(Vec<Record>),
    /// The name isn't there at all.
    NoSuchName,
}

/// The resolver asked.
pub fn resolver() -> SocketAddr {
    let parse = |text: &str| -> Option<SocketAddr> {
        let text = text.trim();
        text.parse::<SocketAddr>().ok().or_else(|| text.trim_matches(|c| c == '[' || c == ']').parse::<IpAddr>().ok().map(|ip| SocketAddr::new(ip, 53)))
    };
    if let Some(set) = std::env::var(RESOLVER_ENV).ok().as_deref().and_then(parse) {
        return set;
    }
    if let Ok(conf) = std::fs::read_to_string("/etc/resolv.conf")
        && let Some(found) = conf.lines().filter_map(|l| l.trim().strip_prefix("nameserver")).find_map(parse)
    {
        return found;
    }
    SocketAddr::from(([1, 1, 1, 1], 53))
}

/// Asks the resolver one question.
pub fn lookup(name: &str, kind: u16) -> Result<Answer, String> {
    lookup_at(resolver(), name, kind)
}

/// Asks a given resolver one question, over UDP, and over TCP if the answer was cut short.
pub fn lookup_at(server: SocketAddr, name: &str, kind: u16) -> Result<Answer, String> {
    let name = name.trim().trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() || name.len() > 253 || name.split('.').any(|l| l.is_empty() || l.len() > 63) {
        return Err("that isn't a name DNS can look up".to_string());
    }
    let id: u16 = {
        let mut b = [0u8; 2];
        getrandom::fill(&mut b).map_err(|_| "no random number for the question".to_string())?;
        u16::from_be_bytes(b)
    };
    let question = ask(id, &name, kind);
    let bind: SocketAddr = if server.is_ipv4() { SocketAddr::from(([0, 0, 0, 0], 0)) } else { "[::]:0".parse().map_err(|_| "no address to ask from".to_string())? };
    let socket = UdpSocket::bind(bind).map_err(|_| "DNS couldn't be asked from here".to_string())?;
    socket.set_read_timeout(Some(WAIT)).map_err(|_| "DNS couldn't be asked from here".to_string())?;
    let mut reply = None;
    for _ in 0..2 {
        if socket.send_to(&question, server).is_err() {
            continue;
        }
        let mut buf = [0u8; 4096];
        // An answer from anywhere but the resolver, or to another question, is ignored.
        while let Ok((n, from)) = socket.recv_from(&mut buf) {
            if from.ip() == server.ip() && n >= 12 && u16::from_be_bytes([buf[0], buf[1]]) == id {
                reply = Some(buf[..n].to_vec());
                break;
            }
        }
        if reply.is_some() {
            break;
        }
    }
    let Some(mut reply) = reply else {
        return Err("the DNS resolver didn't answer".to_string());
    };
    // Cut short: asked again over TCP, which takes an answer of any length.
    if reply[2] & 0x02 != 0 {
        reply = over_tcp(server, &question, id)?;
    }
    read(&reply, kind)
}

fn over_tcp(server: SocketAddr, question: &[u8], id: u16) -> Result<Vec<u8>, String> {
    let failed = || "the DNS resolver didn't answer over TCP".to_string();
    let mut stream = TcpStream::connect_timeout(&server, WAIT).map_err(|_| failed())?;
    stream.set_read_timeout(Some(WAIT)).map_err(|_| failed())?;
    let mut framed = (question.len() as u16).to_be_bytes().to_vec();
    framed.extend_from_slice(question);
    stream.write_all(&framed).map_err(|_| failed())?;
    let mut len = [0u8; 2];
    stream.read_exact(&mut len).map_err(|_| failed())?;
    let mut reply = vec![0u8; u16::from_be_bytes(len) as usize];
    stream.read_exact(&mut reply).map_err(|_| failed())?;
    if reply.len() < 12 || u16::from_be_bytes([reply[0], reply[1]]) != id {
        return Err(failed());
    }
    Ok(reply)
}

/// A question, with recursion asked for and room for a long answer (EDNS0, 4096 bytes).
pub fn ask(id: u16, name: &str, kind: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 1]);
    for label in name.split('.') {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&[0, 1]);
    // OPT: root name, type 41, payload 4096, no flags.
    out.extend_from_slice(&[0, 0, 41, 0x10, 0, 0, 0, 0, 0, 0, 0]);
    out
}

/// A name at `at` in a message, following pointers, and where the name ends there.
fn name_at(msg: &[u8], mut at: usize) -> Result<(String, usize), String> {
    let bad = || "the DNS answer couldn't be read".to_string();
    let mut labels: Vec<String> = Vec::new();
    let mut end = None;
    for _ in 0..64 {
        let len = *msg.get(at).ok_or_else(bad)? as usize;
        if len == 0 {
            return Ok((labels.join("."), end.unwrap_or(at + 1)));
        }
        if len & 0xC0 == 0xC0 {
            let low = *msg.get(at + 1).ok_or_else(bad)? as usize;
            end.get_or_insert(at + 2);
            at = ((len & 0x3F) << 8) | low;
            continue;
        }
        let label = msg.get(at + 1..at + 1 + len).ok_or_else(bad)?;
        labels.push(String::from_utf8_lossy(label).to_ascii_lowercase());
        at += 1 + len;
    }
    Err(bad())
}

/// Reads an answer to a question of type `kind`.
pub fn read(msg: &[u8], kind: u16) -> Result<Answer, String> {
    let bad = || "the DNS answer couldn't be read".to_string();
    if msg.len() < 12 {
        return Err(bad());
    }
    match msg[3] & 0x0F {
        0 => {}
        3 => return Ok(Answer::NoSuchName),
        _ => return Err("the DNS resolver couldn't answer for that name".to_string()),
    }
    let count = |i: usize| u16::from_be_bytes([msg[i], msg[i + 1]]) as usize;
    let (questions, answers) = (count(4), count(6));
    let mut at = 12;
    for _ in 0..questions {
        at = name_at(msg, at)?.1 + 4;
    }
    let mut out = Vec::new();
    for _ in 0..answers {
        let (_, after) = name_at(msg, at)?;
        let head = msg.get(after..after + 10).ok_or_else(bad)?;
        let rtype = u16::from_be_bytes([head[0], head[1]]);
        let rdlen = u16::from_be_bytes([head[8], head[9]]) as usize;
        let start = after + 10;
        let data = msg.get(start..start + rdlen).ok_or_else(bad)?;
        at = start + rdlen;
        if rtype != kind && !(rtype == CNAME && kind != CNAME) {
            continue;
        }
        // A CNAME on the way to what was asked is followed by the resolver; only what was asked is kept.
        if rtype != kind {
            continue;
        }
        let text = match rtype {
            A if data.len() == 4 => IpAddr::from([data[0], data[1], data[2], data[3]]).to_string(),
            AAAA if data.len() == 16 => {
                let b: [u8; 16] = data.try_into().map_err(|_| bad())?;
                IpAddr::from(b).to_string()
            }
            CNAME | PTR => name_at(msg, start)?.0,
            MX if data.len() > 2 => format!("{} {}", u16::from_be_bytes([data[0], data[1]]), name_at(msg, start + 2)?.0),
            TXT => {
                let mut text = String::new();
                let mut i = 0;
                while i < data.len() {
                    let n = data[i] as usize;
                    text.push_str(&String::from_utf8_lossy(data.get(i + 1..i + 1 + n).ok_or_else(bad)?));
                    i += 1 + n;
                }
                text
            }
            _ => continue,
        };
        out.push(Record { kind: rtype, data: text });
    }
    Ok(Answer::Found(out))
}

/// The name a PTR question for an address asks: `4.3.2.1.in-addr.arpa`, or the nibbles of an IPv6 address.
pub fn reverse_name(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            format!("{}.{}.{}.{}.in-addr.arpa", o[3], o[2], o[1], o[0])
        }
        IpAddr::V6(v6) => {
            let mut parts: Vec<String> = Vec::with_capacity(32);
            for byte in v6.octets().iter().rev() {
                parts.push(format!("{:x}", byte & 0x0F));
                parts.push(format!("{:x}", byte >> 4));
            }
            format!("{}.ip6.arpa", parts.join("."))
        }
    }
}

/// A host's name as DNS compares them: lower case, with no dot at the end.
pub fn plain(name: &str) -> String {
    name.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// A TXT record's text, with its spaces made single, to compare.
pub fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A DKIM record's public key, its `p=`, to compare two records by the key alone.
pub fn dkim_key(text: &str) -> Option<String> {
    text.split(';').map(str::trim).find_map(|t| t.strip_prefix("p=")).map(|p| p.chars().filter(|c| !c.is_whitespace()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An answer as a resolver would give it, for one question and its records.
    pub fn answer(id: u16, name: &str, kind: u16, rcode: u8, records: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let q = ask(id, name, kind);
        // The question's own bytes, without the OPT record at its end.
        let question = &q[12..q.len() - 11];
        let mut out = id.to_be_bytes().to_vec();
        out.extend_from_slice(&[0x81, 0x80 | rcode, 0, 1, 0, records.len() as u8, 0, 0, 0, 0]);
        out.extend_from_slice(question);
        for (rtype, data) in records {
            out.extend_from_slice(&[0xC0, 12]);
            out.extend_from_slice(&rtype.to_be_bytes());
            out.extend_from_slice(&[0, 1, 0, 0, 0, 60]);
            out.extend_from_slice(&(data.len() as u16).to_be_bytes());
            out.extend_from_slice(data);
        }
        out
    }

    fn name(n: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for l in n.split('.') {
            out.push(l.len() as u8);
            out.extend_from_slice(l.as_bytes());
        }
        out.push(0);
        out
    }

    #[test]
    fn reads_each_kind_of_record() {
        let a = answer(7, "mail.firm.example", A, 0, &[(A, vec![203, 0, 113, 24])]);
        assert_eq!(read(&a, A).unwrap(), Answer::Found(vec![Record { kind: A, data: "203.0.113.24".into() }]));
        let mut mx = vec![0, 10];
        mx.extend(name("mail.firm.example"));
        assert_eq!(read(&answer(7, "firm.example", MX, 0, &[(MX, mx)]), MX).unwrap(), Answer::Found(vec![Record { kind: MX, data: "10 mail.firm.example".into() }]));
        // A TXT record longer than one string is its strings joined.
        let mut txt = vec![5];
        txt.extend(b"v=DKI");
        txt.push(10);
        txt.extend(b"M1; p=AbCd");
        assert_eq!(read(&answer(7, "s._domainkey.firm.example", TXT, 0, &[(TXT, txt)]), TXT).unwrap(), Answer::Found(vec![Record { kind: TXT, data: "v=DKIM1; p=AbCd".into() }]));
        assert_eq!(read(&answer(7, "nothing.firm.example", A, 3, &[]), A).unwrap(), Answer::NoSuchName);
        assert!(read(&answer(7, "x.example", A, 2, &[]), A).is_err());
        assert!(read(&[0, 1, 2], A).is_err());
    }

    #[test]
    fn reverse_names_and_keys() {
        assert_eq!(reverse_name("203.0.113.24".parse().unwrap()), "24.113.0.203.in-addr.arpa");
        assert!(reverse_name("2001:db8::1".parse().unwrap()).ends_with(".8.b.d.0.1.0.0.2.ip6.arpa"));
        assert_eq!(dkim_key("v=DKIM1; k=rsa; p=MII Bxyz"), Some("MIIBxyz".into()));
        assert_eq!(plain("Mail.Firm.Example."), "mail.firm.example");
    }

    #[test]
    fn asks_a_resolver_over_udp() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            let (_, from) = server.recv_from(&mut buf).unwrap();
            let id = u16::from_be_bytes([buf[0], buf[1]]);
            server.send_to(&answer(id, "firm.example", A, 0, &[(A, vec![192, 0, 2, 1])]), from).unwrap();
        });
        assert_eq!(lookup_at(at, "Firm.Example.", A).unwrap(), Answer::Found(vec![Record { kind: A, data: "192.0.2.1".into() }]));
        handle.join().unwrap();
        assert!(lookup_at(at, "bad..name", A).is_err());
    }
}
