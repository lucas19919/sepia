//! Where Sepia may send a channel's token or secret: only to that vendor's own hosts, over https, compared exactly.
//! A local address, such as a test's fake, only when the operator says so where Sepia runs, with
//! `SEPIA_ALLOW_LOCAL_SERVICES=1`. Model endpoints have no list of hosts, since any OpenAI-compatible server may be
//! one; for them, only keys named `SEPIA_KEY_*` (`crate::keys`) are ever sent.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};

/// The variable an operator sets to `1` to let channels reach local addresses, as the tests' fakes are.
pub const ALLOW_LOCAL: &str = "SEPIA_ALLOW_LOCAL_SERVICES";

/// Whether local addresses are allowed where Sepia runs.
pub fn local_allowed() -> bool {
    std::env::var(ALLOW_LOCAL).is_ok_and(|v| v.trim() == "1")
}

/// An address, as far as Sepia checks it.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    pub https: bool,
    /// In lower case, with an IPv6 address in its brackets.
    pub host: String,
    pub port: Option<u16>,
}

/// Reads an http or https address. `None` for anything else, and for an address holding a name or password, a
/// backslash, or anything but letters, digits, dots, dashes and underscores in its host, so it can't be read as somewhere else.
pub fn parse(url: &str) -> Option<Address> {
    let (https, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else {
        (false, url.strip_prefix("http://")?)
    };
    if url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some(after) = authority.strip_prefix('[') {
        let (inside, tail) = after.split_once(']')?;
        if inside.is_empty() || !inside.chars().all(|c| c.is_ascii_hexdigit() || c == ':') {
            return None;
        }
        (format!("[{}]", inside.to_ascii_lowercase()), tail)
    } else {
        let at = authority.find(':').unwrap_or(authority.len());
        let host = &authority[..at];
        if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_') || host.starts_with('.') || host.ends_with('.') {
            return None;
        }
        (host.to_ascii_lowercase(), &authority[at..])
    };
    let port = match tail_port(port) {
        Ok(port) => port,
        Err(()) => return None,
    };
    Some(Address { https, host, port })
}

fn tail_port(tail: &str) -> Result<Option<u16>, ()> {
    if tail.is_empty() {
        return Ok(None);
    }
    let digits = tail.strip_prefix(':').ok_or(())?;
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(());
    }
    digits.parse().map(Some).map_err(|_| ())
}

/// Whether a host is this machine, by name or address, exactly.
pub fn is_local(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// The names a cloud gives its metadata service, which answers with the machine's own credentials.
const METADATA_NAMES: &[&str] = &["metadata.google.internal", "metadata", "instance-data", "instance-data.ec2.internal", "metadata.tencentyun.com"];

/// Whether a host is somewhere a model endpoint may never be without the operator's say-so: a link-local address,
/// which is where clouds keep their metadata service, a metadata service by its name or its own address, or an
/// unspecified, multicast or broadcast address. This machine and a firm's private network, such as `10.0.0.5`,
/// `100.64.0.1` or `models.internal`, are allowed, since a firm's own model server is usually there.
pub fn is_off_limits(host: &str) -> bool {
    if let Some(inside) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return inside.parse::<IpAddr>().map_or(true, |ip| off_limits_ip(ip));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return off_limits_ip(ip);
    }
    METADATA_NAMES.contains(&host.trim_end_matches('.'))
}

/// The IPv4 address inside an IPv6 one, where a packet to it ends up: a mapped address, one a network translates
/// (NAT64, `64:ff9b::/96` and `64:ff9b:1::/48`), or a 6to4 one (`2002::/16`).
fn ipv4_inside(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = v6.segments();
    let from = |a: u16, b: u16| Ipv4Addr::from((u32::from(a) << 16) | u32::from(b));
    match s {
        [0x64, 0xff9b, 0, 0, 0, 0, a, b] | [0x64, 0xff9b, 1, _, _, _, a, b] | [0x2002, a, b, ..] => Some(from(a, b)),
        _ => v6.to_ipv4_mapped(),
    }
}

/// The same for an address, as a name resolves to it.
pub fn off_limits_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => off_limits_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = ipv4_inside(v6) {
                return off_limits_v4(v4);
            }
            // AWS's metadata service over IPv6.
            let aws: Ipv6Addr = "fd00:ec2::254".parse().unwrap_or(Ipv6Addr::UNSPECIFIED);
            v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80 || v6 == aws
        }
    }
}

fn off_limits_v4(v4: Ipv4Addr) -> bool {
    // Alibaba Cloud's metadata service sits in the shared range, at one address.
    v4.is_link_local() || v4.is_unspecified() || v4.is_multicast() || v4.is_broadcast() || v4 == Ipv4Addr::new(100, 100, 100, 200)
}

/// Whether a name resolves to an address that's off limits, looked up now. One that can't be looked up isn't, since
/// the request will fail anyway. A name could resolve elsewhere by the time the request is made, so this catches a
/// name that plainly points at a metadata service, not one that changes its answer on purpose.
pub fn resolves_off_limits(host: &str, port: u16) -> bool {
    if host.starts_with('[') || host.parse::<IpAddr>().is_ok() {
        return false;
    }
    (host, port).to_socket_addrs().map(|found| found.map(|a| a.ip()).any(off_limits_ip)).unwrap_or(false)
}

/// Whether an address is inside the firm rather than on the internet: this machine, a private network, the shared
/// range carriers use, or IPv6's unique local addresses. An outside service an action calls, through a webhook, may
/// only be there when the operator allows local services, so a call can't be pointed at the firm's own systems.
pub fn inside_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => inside_v4(v4),
        IpAddr::V6(v6) => match ipv4_inside(v6) {
            Some(v4) => inside_v4(v4),
            None => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
        },
    }
}

fn inside_v4(v4: Ipv4Addr) -> bool {
    let [a, b, ..] = v4.octets();
    v4.is_loopback() || v4.is_private() || (a == 100 && (64..128).contains(&b))
}

/// Why an outside service's address may not be called, if it mayn't: its host is off limits, or it, or any address its
/// name has now, is inside the firm and local services aren't allowed. Says what's wrong without naming the host. The
/// connector looks the name up again as it sends, and sends to the address it checked then.
pub fn outside_refused(address: &Address) -> Option<String> {
    let port = address.port.unwrap_or(if address.https { 443 } else { 80 });
    let literal = address.host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().ok();
    let found: Vec<IpAddr> = match literal {
        Some(ip) => vec![ip],
        None => (address.host.as_str(), port).to_socket_addrs().map(|a| a.map(|s| s.ip()).collect()).unwrap_or_default(),
    };
    if is_off_limits(&address.host) || found.iter().any(|ip| off_limits_ip(*ip)) {
        return Some("the service's address points at a cloud's metadata service or an address no service has".to_string());
    }
    if (is_local(&address.host) || found.iter().any(|ip| inside_ip(*ip))) && !local_allowed() {
        return Some(format!("the service's address points at this machine or a private network, which needs {ALLOW_LOCAL}=1 where Sepia runs"));
    }
    if !address.https && !(is_local(&address.host) && local_allowed()) {
        return Some("the service's address has to use https, unless it's on this machine".to_string());
    }
    None
}

/// The variable that says Sepia runs in production, where a source's private address needs pinning.
pub const PROD: &str = "SEPIA_PROD";
/// The variable a connector is started with when its source has a private host pinned: that `host:port`, and nothing
/// else. The worker sets it from `sepia.private_peers`.
pub const PRIVATE_PEER: &str = "SEPIA_PRIVATE_PEER";

/// Whether Sepia runs in production (`SEPIA_PROD=1`).
pub fn in_production() -> bool {
    std::env::var(PROD).is_ok_and(|v| v.trim() == "1")
}

/// A private `host:port` an admin pinned for one source (`sepia.private_peers`): a firm's NAS on Tailscale
/// (`100.64.0.0/10`), WireGuard or its LAN, which that source alone may reach in production.
#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    /// In lower case, an IPv6 address without its brackets.
    pub host: String,
    pub port: u16,
}

impl Peer {
    /// Reads `host:port` as the worker passes it in `SEPIA_PRIVATE_PEER`, or `[v6]:port`.
    pub fn read(text: &str) -> Option<Peer> {
        let text = text.trim();
        let (host, port) = match text.strip_prefix('[') {
            Some(after) => {
                let (inside, tail) = after.split_once(']')?;
                (inside, tail.strip_prefix(':')?)
            }
            None => text.rsplit_once(':')?,
        };
        let port: u16 = port.parse().ok().filter(|p| *p > 0)?;
        let host = plain_host(host)?;
        Some(Peer { host, port })
    }

    /// As the worker passes it on: `host:port`, or `[v6]:port`.
    pub fn written(&self) -> String {
        if self.host.contains(':') { format!("[{}]:{}", self.host, self.port) } else { format!("{}:{}", self.host, self.port) }
    }

    fn is(&self, host: &str, port: u16) -> bool {
        plain_host(host).is_some_and(|h| h == self.host) && port == self.port
    }
}

/// A host as a pin or a login names it: a name of letters, digits, dots, dashes and underscores, or an address, in lower
/// case and without brackets. `None` for anything else.
fn plain_host(host: &str) -> Option<String> {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if host.parse::<IpAddr>().is_ok() {
        return Some(host);
    }
    let plain = !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_');
    plain.then_some(host)
}

/// `is_off_limits` for a host as `plain_host` gives it, with an IPv6 address unbracketed.
fn off_limits_host(host: &str) -> bool {
    match host.parse::<IpAddr>() {
        Ok(ip) => off_limits_ip(ip),
        Err(_) => is_off_limits(host),
    }
}

/// The addresses a host is, now: itself if it's an address, or what its name resolves to. Empty when a name can't be
/// looked up.
fn addresses(host: &str, port: u16) -> Vec<IpAddr> {
    match host.parse::<IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) => (host, port).to_socket_addrs().map(|found| found.map(|a| a.ip()).collect()).unwrap_or_default(),
    }
}

/// Whether an address is on a private network a firm runs: RFC 1918, the shared range Tailscale uses (`100.64.0.0/10`),
/// or IPv6's unique local addresses. Not this machine, which only `SEPIA_ALLOW_LOCAL_SERVICES` opens.
pub fn private_ip(ip: IpAddr) -> bool {
    inside_ip(ip) && !ip.is_loopback() && !ip.to_canonical().is_loopback()
}

/// Why a host can't be pinned for a source, if it can't: it has to be a private address, or a name that resolves only
/// to private addresses, and never this machine or a cloud's metadata service. Says what's wrong without naming it.
pub fn pin_refused(host: &str, port: u16) -> Option<String> {
    let Some(host) = plain_host(host) else { return Some("the host isn't a host name or address".to_string()) };
    if port == 0 {
        return Some("the port has to be a number from 1 to 65535".to_string());
    }
    if off_limits_host(&host) {
        return Some("the host is a cloud's metadata service or an address no system has, which is never pinned".to_string());
    }
    let found = addresses(&host, port);
    if found.iter().any(|ip| off_limits_ip(*ip)) {
        return Some("the host's name points at a cloud's metadata service, which is never pinned".to_string());
    }
    if is_local(&host) || found.iter().any(|ip| ip.is_loopback() || ip.to_canonical().is_loopback()) {
        return Some("the host is this machine, which isn't pinned: a system on Sepia's own server needs SEPIA_ALLOW_LOCAL_SERVICES=1, which production refuses".to_string());
    }
    if found.iter().any(|ip| !private_ip(*ip)) {
        return Some("the host is on the internet, so it needs no pin: only a private address, on Tailscale, WireGuard or the firm's network, is pinned".to_string());
    }
    if host.parse::<IpAddr>().is_err() && found.is_empty() {
        return Some("the host's name can't be looked up from Sepia's server: give its private address, or a name Sepia's server resolves".to_string());
    }
    None
}

/// Why a source's connector may not reach `host:port`, if it mayn't. A cloud's metadata service never, pinned or
/// not. This machine only when local services are allowed. A private address, by itself or by what its name resolves
/// to now, in production only when it's exactly the `host:port` pinned for this source; outside production, as a
/// developer's machine reaches its own network, always. Anything on the internet, always. Says what's wrong without
/// naming the host. The connector checks again as it connects, and follows no redirect.
pub fn source_refused(host: &str, port: u16, pinned: Option<&Peer>, production: bool) -> Option<String> {
    let Some(name) = plain_host(host) else { return Some("the address has no host Sepia can read".to_string()) };
    if off_limits_host(&name) {
        return Some("the address is a cloud's metadata service or an address no system has, which Sepia never reaches, pinned or not".to_string());
    }
    let found = addresses(&name, port);
    if found.iter().any(|ip| off_limits_ip(*ip)) {
        return Some("the address's name points at a cloud's metadata service, which Sepia never reaches, pinned or not".to_string());
    }
    if is_local(&name) || found.iter().any(|ip| ip.is_loopback() || ip.to_canonical().is_loopback()) {
        return (!local_allowed()).then(|| format!("the address is this machine, which needs {ALLOW_LOCAL}=1 where Sepia runs"));
    }
    if production && found.iter().any(|ip| private_ip(*ip)) && !pinned.is_some_and(|p| p.is(&name, port)) {
        return Some(format!(
            "the address is on a private network, and in production a source reaches one only once an admin pins exactly that host and port for it ({PROD}=1)"
        ));
    }
    None
}

/// Whether an address is this machine, over http or https.
pub fn is_local_url(url: &str) -> bool {
    parse(url).is_some_and(|a| is_local(&a.host))
}

/// Whether Sepia may send a secret to this address: https to one of `hosts` exactly, on the default port, or, when
/// `local` is true, any port on this machine.
pub fn allowed_with(url: &str, hosts: &[&str], local: bool) -> bool {
    let Some(address) = parse(url) else { return false };
    if is_local(&address.host) {
        return local;
    }
    address.https && address.port.is_none_or(|p| p == 443) && hosts.contains(&address.host.as_str())
}

/// The same, with local addresses allowed only if the operator said so where Sepia runs.
pub fn allowed(url: &str, hosts: &[&str]) -> bool {
    allowed_with(url, hosts, local_allowed())
}

/// Why an address was refused, for settings.
pub fn why_not(field: &str, what: &str, default: &str) -> String {
    format!(
        "`{field}` is {what}, {default}. Sepia only sends its keys there. A local address, for a test's fake, works only when {ALLOW_LOCAL}=1 is set where Sepia runs."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLACK: &[&str] = &["slack.com"];

    #[test]
    fn a_vendor_host_is_matched_exactly() {
        assert!(allowed_with("https://slack.com/api", SLACK, false));
        assert!(allowed_with("https://SLACK.com:443/api", SLACK, false));
        for url in [
            "http://slack.com/api",
            "https://slack.com.evil.example/api",
            "https://evil.example/slack.com",
            "https://slack.com@evil.example/api",
            "https://evil.example\\@slack.com/api",
            "https://slack.com:8443/api",
            "https://notslack.com/api",
            "https://api.slack.com.evil.example",
            "https://slack.com./api",
            "ftp://slack.com/api",
            "https://slack.com /api",
        ] {
            assert!(!allowed_with(url, SLACK, false), "{url}");
            assert!(!allowed_with(url, SLACK, true), "{url}");
        }
    }

    #[test]
    fn a_metadata_service_is_off_limits_and_a_private_network_isnt() {
        for host in [
            "169.254.169.254", "169.254.0.1", "0.0.0.0", "224.0.0.1", "255.255.255.255", "100.100.100.200", "[fe80::1]", "[::]",
            "[ff02::1]", "[fd00:ec2::254]", "[::ffff:169.254.169.254]", "metadata.google.internal", "metadata.google.internal.",
            "metadata", "[not-an-address]",
            // An IPv4 address written inside an IPv6 one, as a network that translates between them reads it.
            "[64:ff9b::a9fe:a9fe]", "[64:ff9b:1::a9fe:a9fe]", "[2002:a9fe:a9fe::1]",
        ] {
            assert!(is_off_limits(host), "{host}");
        }
        for host in [
            "10.0.0.5", "172.16.1.1", "192.168.1.10", "100.64.0.1", "[fd12::1]", "models.internal", "localhost", "127.0.0.1", "[::1]",
            "api.openai.com", "8.8.8.8", "[64:ff9b::808:808]",
        ] {
            assert!(!is_off_limits(host), "{host}");
        }
        // A name is looked up; one that resolves to this machine is fine.
        assert!(!resolves_off_limits("localhost", 80));
    }

    #[test]
    fn an_outside_service_is_never_inside_the_firm() {
        for ip in ["127.0.0.1", "10.1.2.3", "172.31.0.1", "192.168.0.9", "100.64.0.1", "100.127.255.1", "::1", "fd12::1", "::ffff:10.0.0.1"] {
            assert!(inside_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["93.184.216.34", "8.8.8.8", "100.128.0.1", "2606:2800:220:1::"] {
            assert!(!inside_ip(ip.parse().unwrap()), "{ip}");
        }
        // Without the operator's say-so, which a test can't change safely for the rest, an address inside is refused.
        if !local_allowed() {
            for url in ["https://10.0.0.5/hook", "https://[fd12::1]/hook", "http://127.0.0.1:9000", "https://localhost/x"] {
                assert!(outside_refused(&parse(url).unwrap()).is_some(), "{url}");
            }
        }
        for url in ["https://169.254.169.254/latest", "https://metadata.google.internal/x", "https://[fe80::1]/x"] {
            assert!(outside_refused(&parse(url).unwrap()).unwrap().contains("metadata"), "{url}");
        }
        assert!(outside_refused(&parse("http://93.184.216.34/hook").unwrap()).unwrap().contains("https"));
        assert_eq!(outside_refused(&parse("https://93.184.216.34/hook").unwrap()), None);
    }

    #[test]
    fn a_private_host_is_pinned_only_when_its_private() {
        for (host, port) in [("100.64.0.7", 445), ("10.0.0.5", 22), ("192.168.1.20", 5006), ("172.20.0.3", 2222), ("fd12::7", 22), ("[fd12::7]", 22)] {
            assert_eq!(pin_refused(host, port), None, "{host}");
        }
        for (host, port, said) in [
            ("169.254.169.254", 80, "metadata"),
            ("metadata.google.internal", 80, "metadata"),
            ("100.100.100.200", 80, "metadata"),
            ("[fe80::1]", 80, "metadata"),
            ("127.0.0.1", 22, "this machine"),
            ("localhost", 22, "this machine"),
            ("::1", 22, "this machine"),
            ("8.8.8.8", 22, "internet"),
            ("10.0.0.5", 0, "port"),
            ("nas/../x", 22, "host"),
            ("nas@evil", 22, "host"),
        ] {
            assert!(pin_refused(host, port).is_some_and(|why| why.contains(said)), "{host}: {:?}", pin_refused(host, port));
        }
    }

    #[test]
    fn a_pinned_host_is_reached_by_its_source_alone_in_production() {
        let nas = Peer::read("100.64.0.7:22").unwrap();
        assert_eq!(nas, Peer { host: "100.64.0.7".into(), port: 22 });
        assert_eq!(Peer::read("[FD12::7]:22").unwrap().written(), "[fd12::7]:22");
        for bad in ["100.64.0.7", "100.64.0.7:0", "100.64.0.7:x", "a b:22", ""] {
            assert_eq!(Peer::read(bad), None, "{bad}");
        }
        // Pinned for this source, at exactly that host and port.
        assert_eq!(source_refused("100.64.0.7", 22, Some(&nas), true), None);
        // Another source, with no pin or another's, and another port on the same host, are refused in production.
        let other = Peer::read("10.0.0.9:22").unwrap();
        for (host, port, pin) in [("100.64.0.7", 22, None), ("100.64.0.7", 22, Some(&other)), ("100.64.0.7", 2222, Some(&nas)), ("10.1.1.1", 22, Some(&nas))] {
            assert!(source_refused(host, port, pin, true).is_some_and(|why| why.contains("pins")), "{host}:{port}");
        }
        // Outside production a developer's own network is reached as it always was.
        assert_eq!(source_refused("100.64.0.7", 22, None, false), None);
        // A metadata service is never reached, even pinned, in production or not.
        let metadata = Peer { host: "169.254.169.254".into(), port: 80 };
        for production in [true, false] {
            assert!(source_refused("169.254.169.254", 80, Some(&metadata), production).is_some_and(|why| why.contains("metadata")));
            assert!(source_refused("metadata.google.internal", 80, None, production).is_some_and(|why| why.contains("metadata")));
        }
        // The internet needs no pin.
        assert_eq!(source_refused("93.184.216.34", 443, None, true), None);
        // Nothing said names the host.
        assert!(!source_refused("100.64.0.7", 22, None, true).unwrap().contains("100.64"));
    }

    #[test]
    fn a_local_address_needs_the_operators_say_so() {
        for url in ["http://127.0.0.1:9000/api", "http://localhost:80", "https://[::1]:8443/x"] {
            assert!(!allowed_with(url, SLACK, false), "{url}");
            assert!(allowed_with(url, SLACK, true), "{url}");
        }
        // Not this machine, however it starts.
        for url in ["http://localhost.evil.example/api", "http://127.0.0.1.evil.example/", "http://127.0.0.10/", "http://localhost@evil.example/"] {
            assert!(!allowed_with(url, SLACK, true), "{url}");
            assert!(!is_local_url(url), "{url}");
        }
    }
}
