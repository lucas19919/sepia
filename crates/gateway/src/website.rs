//! Reading a firm's own public website, once, as setup asks: its front page and the pages that say who the firm is.
//! Only over https, to addresses on the internet. Every address a name resolves to is checked as the connection is
//! made, and again after each redirect, so a name can't point Sepia at the firm's own network. Nothing but the request
//! for the page is sent.

use crate::hosts::{self, Address};
use std::io::Read;
use std::time::Duration;
use ureq::config::Config;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

/// The most of a page that's read, in bytes, and of its text that's kept, in characters.
const MOST_BYTES: u64 = 1024 * 1024;
const MOST_TEXT: usize = 6000;
/// How many times a page may send Sepia on, and how many pages are read besides the front one.
const MOST_HOPS: usize = 4;
const MORE_PAGES: usize = 2;
const LONGEST: Duration = Duration::from_secs(10);

/// What a website's pages say.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Website {
    /// Where its front page was, in the end.
    pub url: String,
    /// The name it gives itself, its title, and its own short description.
    pub name: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    /// What its pages say, without their markup.
    pub text: String,
}

/// Looks names up as usual, and refuses any that has an address inside the firm or off limits.
#[derive(Debug, Default)]
struct Outside(DefaultResolver);

impl Resolver for Outside {
    fn resolve(&self, uri: &ureq::http::Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let inside = found.iter().any(|a| hosts::off_limits_ip(a.ip()) || (hosts::inside_ip(a.ip()) && !hosts::local_allowed()));
        if inside { Err(ureq::Error::HostNotFound) } else { Ok(found) }
    }
}

/// The address somebody typed, such as `firm.example`, as the one to read. Plain http becomes https, unless it's this
/// machine and local services are allowed.
fn address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let local = |rest: &str| hosts::local_allowed() && hosts::parse(&format!("http://{rest}")).is_some_and(|a| hosts::is_local(&a.host));
    let lower = typed.to_ascii_lowercase();
    let url = if lower.starts_with("https://") {
        typed.to_string()
    } else if lower.starts_with("http://") {
        let rest = &typed["http://".len()..];
        format!("{}://{rest}", if local(rest) { "http" } else { "https" })
    } else if typed.contains("://") {
        return None;
    } else {
        format!("{}://{typed}", if local(typed) { "http" } else { "https" })
    };
    let Address { host, port, .. } = hosts::parse(&url)?;
    let here = hosts::is_local(&host) && hosts::local_allowed();
    (here || (host.contains('.') && matches!(port, None | Some(443)) && !hosts::is_off_limits(&host))).then_some(url)
}

/// A link on a page, as a whole address.
fn joined(page: &str, link: &str) -> Option<String> {
    let link = link.split('#').next().unwrap_or_default().trim();
    let scheme_end = page.find("://")? + 3;
    let root_end = page[scheme_end..].find(['/', '?']).map_or(page.len(), |i| i + scheme_end);
    let lower = link.to_ascii_lowercase();
    if link.is_empty() {
        None
    } else if lower.starts_with("https://") || lower.starts_with("http://") {
        address(link)
    } else if let Some(rest) = link.strip_prefix("//") {
        address(rest)
    } else if link.starts_with('/') {
        address(&format!("{}{link}", &page[..root_end]))
    } else if link.split(['/', '?']).next().is_some_and(|first| first.contains(':')) {
        None
    } else {
        let path = page[root_end..].split('?').next().unwrap_or_default();
        let folder = path.rfind('/').map_or("/", |i| &path[..=i]);
        address(&format!("{}{folder}{link}", &page[..root_end]))
    }
}

/// One page's markup, and where it was in the end.
fn page(agent: &ureq::Agent, url: &str) -> Option<(String, String)> {
    let mut url = url.to_string();
    for _ in 0..=MOST_HOPS {
        let mut response = agent.get(&url).header("Accept", "text/html").header("User-Agent", "Mozilla/5.0 (compatible; Sepia)").call().ok()?;
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        match response.status().as_u16() {
            200..=299 => {
                if !header("content-type").is_some_and(|t| t.to_ascii_lowercase().contains("html")) {
                    return None;
                }
                let mut bytes = Vec::new();
                response.body_mut().as_reader().take(MOST_BYTES).read_to_end(&mut bytes).ok()?;
                return Some((url, String::from_utf8_lossy(&bytes).into_owned()));
            }
            301 | 302 | 303 | 307 | 308 => url = joined(&url, &header("location")?)?,
            _ => return None,
        }
    }
    None
}

/// Reads a website. `None` when it can't be: the address isn't one, nothing answers there, or it's inside the firm.
/// Which it was isn't said, so an address can't be used to find out what the firm's network holds.
pub fn read(typed: &str) -> Option<Website> {
    let config = ureq::Agent::config_builder().timeout_global(Some(LONGEST)).http_status_as_error(false).max_redirects(0).proxy(None).build();
    let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Outside::default());
    let (url, html) = page(&agent, &address(typed)?)?;
    let front = Parsed::from(&html);
    let host = hosts::parse(&url)?.host;
    let mut more: Vec<String> = Vec::new();
    for (link, says) in &front.links {
        if let Some(link) = joined(&url, link).filter(|l| hosts::parse(l).is_some_and(|a| a.host == host))
            && says_who(&format!("{link} {says}"))
            && link.trim_end_matches('/') != url.trim_end_matches('/')
            && !more.contains(&link)
        {
            more.push(link);
        }
    }
    let mut text = front.text.chars().take(MOST_TEXT / 2).collect::<String>();
    for link in more.iter().take(MORE_PAGES) {
        if let Some((_, html)) = page(&agent, link) {
            text.push('\n');
            text.extend(Parsed::from(&html).text.chars().take(MOST_TEXT / 4));
        }
    }
    Some(Website { url, name: front.name, title: front.title, description: front.description, text })
}

/// Whether a link's address or words say it's the page about the firm, in English or German.
fn says_who(link: &str) -> bool {
    let link = link.to_lowercase();
    ["about", "über uns", "ueber-uns", "uber-uns", "unternehmen", "company", "impressum", "imprint"].iter().any(|w| link.contains(w))
}

/// What a page's markup holds that Sepia reads.
#[derive(Debug, Default)]
struct Parsed {
    name: Option<String>,
    title: Option<String>,
    description: Option<String>,
    text: String,
    /// Each link's address and its words.
    links: Vec<(String, String)>,
}

/// Elements whose insides aren't words on the page.
const SILENT: &[&str] = &["script", "style", "noscript", "svg", "template", "iframe", "head"];
/// Elements that stay within a line.
const INLINE: &[&str] = &["a", "b", "i", "em", "strong", "span", "small", "u", "sup", "sub", "mark", "abbr"];

impl Parsed {
    fn from(html: &str) -> Parsed {
        let mut out = Parsed::default();
        let lower = html.to_ascii_lowercase();
        let (mut at, mut link): (usize, Option<(String, usize)>) = (0, None);
        // Silent elements are passed over whole, but a page's head is where its title and description are.
        while let Some(open) = html[at..].find('<').map(|i| i + at) {
            push_text(&mut out.text, &html[at..open]);
            if html[open..].starts_with("<!--") {
                at = html[open..].find("-->").map_or(html.len(), |i| open + i + 3);
                continue;
            }
            let Some(end) = tag_end(html, open) else { break };
            let tag = &html[open + 1..end];
            at = end + 1;
            let closing = tag.starts_with('/');
            let name: String = tag.trim_start_matches('/').chars().take_while(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
            if !INLINE.contains(&name.as_str()) && !out.text.ends_with('\n') {
                out.text.push('\n');
            }
            let inside = |from: usize| lower[from..].find(&format!("</{name}")).map(|i| i + from);
            match name.as_str() {
                "meta" => out.meta(tag),
                "title" if !closing && out.title.is_none() => {
                    let end = inside(at).unwrap_or(at);
                    out.title = one_line(&html[at..end], 200);
                    at = end;
                }
                "head" => {}
                n if !closing && !tag.ends_with('/') && SILENT.contains(&n) => at = inside(at).unwrap_or(html.len()),
                "a" if !closing => link = attribute(tag, "href").map(|href| (href, out.text.len())),
                "a" => {
                    if let Some((href, from)) = link.take() {
                        let says = out.text.get(from..).unwrap_or_default().trim().to_string();
                        out.links.push((href, says));
                    }
                }
                _ => {}
            }
        }
        out.text = out.text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
        out
    }

    fn meta(&mut self, tag: &str) {
        let Some(says) = attribute(tag, "content").and_then(|c| one_line(&c, 400)) else { return };
        match attribute(tag, "name").or_else(|| attribute(tag, "property")).unwrap_or_default().to_ascii_lowercase().as_str() {
            "og:site_name" => self.name = Some(says),
            "description" => self.description = Some(says),
            "og:description" if self.description.is_none() => self.description = Some(says),
            _ => {}
        }
    }
}

/// Where a tag ends, past any `>` inside its quotes.
fn tag_end(html: &str, open: usize) -> Option<usize> {
    let mut quote = None;
    for (i, c) in html[open..].char_indices() {
        match (quote, c) {
            (None, '>') => return Some(open + i),
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            _ => {}
        }
    }
    None
}

/// What an attribute of a tag says.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name).map(|i| i + from) {
        from = i + name.len();
        let apart = lower[..i].chars().next_back().is_some_and(char::is_whitespace);
        if let Some(value) = tag[from..].trim_start().strip_prefix('=').filter(|_| apart) {
            let value = value.trim_start();
            let said = match value.chars().next() {
                Some(q @ ('"' | '\'')) => value[1..].split(q).next(),
                _ => value.split(char::is_whitespace).next(),
            };
            return said.map(unescaped);
        }
    }
    None
}

fn push_text(out: &mut String, text: &str) {
    for word in unescaped(text).split_inclusive(char::is_whitespace) {
        let bare = word.trim();
        if !bare.is_empty() {
            out.push_str(bare);
        }
        if word.ends_with(char::is_whitespace) && !out.ends_with([' ', '\n']) {
            out.push(' ');
        }
    }
}

/// Words on one line, or none.
pub fn one_line(text: &str, longest: usize) -> Option<String> {
    let line = unescaped(text).split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let line: String = line.chars().take(longest).collect();
    (!line.is_empty()).then_some(line)
}

/// Text with its character references as the characters they stand for, as far as a firm's name and words use them.
fn unescaped(text: &str) -> String {
    const NAMED: &[(&str, &str)] = &[
        ("amp", "&"), ("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'"), ("nbsp", " "), ("shy", ""), ("auml", "ä"), ("ouml", "ö"), ("uuml", "ü"),
        ("Auml", "Ä"), ("Ouml", "Ö"), ("Uuml", "Ü"), ("szlig", "ß"), ("eacute", "é"), ("ndash", "–"), ("mdash", "—"), ("middot", "·"), ("copy", "©"), ("reg", "®"),
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let meant = rest.find(';').filter(|end| *end <= 10).and_then(|end| {
            let name = &rest[1..end];
            let said = match name.strip_prefix('#') {
                Some(n) => n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32).map(String::from),
                None => NAMED.iter().find(|(n, _)| *n == name).map(|(_, c)| c.to_string()),
            };
            said.map(|said| (said, end + 1))
        });
        match meant {
            Some((said, end)) => {
                out.push_str(&said);
                rest = &rest[end..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_read_as_its_words_without_its_markup() {
        let p = Parsed::from(
            "<html><head><title>Kranz &amp; Söhne | Start</title><meta name=\"description\" content='Building materials > for trades'>\
             <meta property=og:site_name content=\"Kranz\"><style>p{}</style></head><body><!-- <p>no</p> --><script>if (a<b) {}</script>\
             <h1>Gute&nbsp;<b>Baustoffe</b></h1><p>Seit 1962.</p><a href='/ueber-uns?x=1#top'>Über uns</a><a href=\"mailto:a@b.example\">Mail</a></body>",
        );
        assert_eq!(p.title.as_deref(), Some("Kranz & Söhne | Start"));
        assert_eq!((p.name.as_deref(), p.description.as_deref()), (Some("Kranz"), Some("Building materials > for trades")));
        assert_eq!(p.text, "Gute Baustoffe\nSeit 1962.\nÜber unsMail");
        assert_eq!(p.links[0], ("/ueber-uns?x=1#top".to_string(), "Über uns".to_string()));
        // Markup cut off anywhere is read as far as it goes.
        for cut in ["<", "<a href='", "<script>ü", "<!-- ü", "&#x", "<title>ü", "</", "&amp"] {
            Parsed::from(cut);
        }
    }

    #[test]
    fn a_link_is_followed_from_the_page_it_is_on() {
        let page = "https://firm.example/de/start?a=/b";
        assert_eq!(joined(page, "/about#x").as_deref(), Some("https://firm.example/about"));
        assert_eq!(joined(page, "team").as_deref(), Some("https://firm.example/de/team"));
        assert_eq!(joined(page, "//www.firm.example/").as_deref(), Some("https://www.firm.example/"));
        assert_eq!(joined(page, "http://www.firm.example/").as_deref(), Some("https://www.firm.example/"));
        assert_eq!(joined(page, "mailto:a@b.example"), None);
        assert_eq!(joined(page, "javascript:alert(1)"), None);
    }

    #[test]
    fn guard_only_a_website_on_the_internet_is_read() {
        assert_eq!(address(" firm.example ").as_deref(), Some("https://firm.example"));
        assert_eq!(address("http://firm.example/de").as_deref(), Some("https://firm.example/de"));
        for refused in ["", "intranet", "ftp://firm.example", "file:///etc/passwd", "firm.example:8080", "me@firm.example", "169.254.169.254", "metadata.google.internal", "https://firm.example\\@10.0.0.1"] {
            assert_eq!(address(refused), None, "{refused}");
        }
        // An address inside the firm looks like a website's, and is refused as the connection would be made.
        let config = ureq::Agent::config_builder().proxy(None).build();
        let timeout = || NextTimeout { after: ureq::unversioned::transport::time::Duration::NotHappening, reason: ureq::Timeout::Global, per_read: None, per_write: None };
        for inside in ["https://127.0.0.1/", "https://10.0.0.5/", "https://192.168.1.1/", "https://[::1]/", "https://[fd00::1]/", "https://[::ffff:10.0.0.1]/", "https://169.254.169.254/"] {
            assert!(Outside::default().resolve(&inside.parse().unwrap(), &config, timeout()).is_err(), "{inside}");
        }
    }
}
