//! The `solidcraft://open` link any web page can carry, and the address a user pastes into
//! File › Open from Link… (docs/workshop-links.md):
//!
//! ```text
//! solidcraft://open?url=<percent-encoded https address>
//! ```
//!
//! Unlike a Workshop link it names a place to fetch from, so it is read strictly: https only, no
//! user name or password, no fragment, plain ASCII, a file name that ends in `.sc`. Everything
//! else is refused before anything is asked or fetched. The site is kept apart from the rest of
//! the address, because the question shows it.

/// The scheme and host of the link form that carries an address.
const PREFIX: &str = "solidcraft://open?url=";
/// The longest address, in bytes.
pub const MAX_ADDRESS: usize = 2048;
/// The longest link: every byte of the longest address may be escaped (`%2F`).
pub const MAX_LINK: usize = PREFIX.len() + 3 * MAX_ADDRESS;
/// The longest host name (RFC 1035).
const MAX_HOST: usize = 253;
/// The longest file name shown and kept, in bytes (a file system takes 255).
const MAX_NAME: usize = 200;

/// A checked https address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// The whole address, as it is asked for.
    pub url: String,
    /// The host, in lower case, with its port when that isn't 443: what the question shows.
    pub site: String,
}

/// A design on the web: where it is and the name it is shown and kept under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebDesign {
    pub address: Address,
    /// The address's last segment, decoded; ends in `.sc`, holds no path.
    pub name: String,
}

/// Whether `text` could be a link of this form at all: the cheap check before it is handed on.
pub fn looks_like_link(text: &str) -> bool {
    text.len() <= MAX_LINK && text.get(..PREFIX.len()).is_some_and(|p| p.eq_ignore_ascii_case(PREFIX))
}

/// A `solidcraft://open` link, strictly; `None` for anything else.
pub fn parse(link: &str) -> Option<WebDesign> {
    if link.len() > MAX_LINK {
        return None;
    }
    let value = link.strip_prefix(PREFIX)?;
    // One parameter only, and its value escaped: a bare `&`, `#` or `?` belongs to the link
    // itself, so what was meant isn't certain.
    if value.bytes().any(|b| matches!(b, b'&' | b'#' | b'?' | b'+')) {
        return None;
    }
    design(&decoded(value)?)
}

/// What a user pasted: a `solidcraft://open` link or the https address itself.
pub fn pasted(text: &str) -> Option<WebDesign> {
    let text = text.trim();
    if looks_like_link(text) { parse(text) } else { design(text) }
}

/// The design at `url`, when the address is one SolidCraft asks for and names a `.sc` file.
fn design(url: &str) -> Option<WebDesign> {
    let address = address(url)?;
    let path = address.url.split('?').next()?;
    // The authority has no `.sc` file: at least one `/` must follow it.
    let (_, path) = path.strip_prefix("https://")?.split_once('/')?;
    let name = decoded(path.rsplit('/').next()?)?;
    let stem = name.len().checked_sub(3).and_then(|at| name.is_char_boundary(at).then(|| name.split_at(at)))?;
    if stem.0.trim_matches(['.', ' ']).is_empty() || !stem.1.eq_ignore_ascii_case(".sc") || name.len() > MAX_NAME || device(stem.0) {
        return None;
    }
    // A name that can't be a plain file name everywhere, or that could be shown as another one
    // (text direction marks), is refused rather than changed.
    let plain = |c: char| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !hidden(c);
    name.chars().all(plain).then_some(WebDesign { address, name })
}

/// Whether Windows takes a file named `stem` for a device, whatever its extension.
fn device(stem: &str) -> bool {
    let first = stem.split('.').next().unwrap_or_default().trim().to_ascii_uppercase();
    let numbered = |p: &str| first.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.bytes().all(|b| b.is_ascii_digit()));
    matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
}

/// Characters that draw nothing or turn the text around them.
fn hidden(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// An https address SolidCraft asks for; also each address a site redirects to.
pub fn address(url: &str) -> Option<Address> {
    if url.len() > MAX_ADDRESS {
        return None;
    }
    // ASCII that an address holds as it is. A backslash would be read as a slash by some
    // programs and not by others; a fragment is never sent.
    let allowed = |b: u8| b.is_ascii_graphic() && !matches!(b, b'\\' | b'#' | b'"' | b'<' | b'>' | b'^' | b'`' | b'{' | b'|' | b'}');
    if !url.bytes().all(allowed) {
        return None;
    }
    let rest = url.get(..8).filter(|p| p.eq_ignore_ascii_case("https://")).and_then(|p| url.get(p.len()..))?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let authority = authority.to_ascii_lowercase();
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => (host, Some(port)),
        _ => (authority.as_str(), None),
    };
    if !is_host(host) {
        return None;
    }
    let port = match port {
        None => None,
        Some(port) if (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit()) => {
            Some(port.parse::<u16>().ok().filter(|p| *p != 0)?).filter(|p| *p != 443)
        }
        Some(_) => return None,
    };
    let site = match port {
        Some(port) => std::format!("{host}:{port}"),
        None => host.to_string(),
    };
    let slash = if tail.starts_with('/') { "" } else { "/" };
    Some(Address { url: std::format!("https://{site}{slash}{tail}"), site })
}

/// Where `location`, a redirect's answer to `from`, leads. `None` when it isn't an address
/// SolidCraft asks for.
pub fn redirected(from: &Address, location: &str) -> Option<Address> {
    if location.starts_with('/') && !location.starts_with("//") {
        return address(&std::format!("https://{}{location}", from.site));
    }
    address(location)
}

/// A host name (an internationalized one in its `xn--` form), an IPv4 address, or an IPv6
/// address in brackets.
fn is_host(host: &str) -> bool {
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return inner.parse::<std::net::Ipv6Addr>().is_ok();
    }
    let label = |l: &str| {
        let bytes = l.as_bytes();
        let edge = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        bytes.len() <= 63
            && bytes.first().is_some_and(edge)
            && bytes.last().is_some_and(edge)
            && bytes.iter().all(|b| edge(b) || matches!(b, b'-' | b'_'))
    };
    if host.len() > MAX_HOST || !host.split('.').all(label) {
        return false;
    }
    // A last label of digits means an IPv4 address; other spellings of one (`127.1`) are refused.
    let numeric =
        host.rsplit('.').next().is_some_and(|l| l.starts_with(|c: char| c.is_ascii_digit()) && l.bytes().all(|b| b.is_ascii_hexdigit() || b == b'x'));
    !numeric || host.parse::<std::net::Ipv4Addr>().is_ok()
}

/// `text` with its percent escapes decoded; `None` for a bad escape or text that isn't UTF-8.
fn decoded(text: &str) -> Option<String> {
    let digit = |b: u8| char::from(b).to_digit(16).and_then(|d| u8::try_from(d).ok());
    let mut bytes = Vec::new();
    let mut rest = text.bytes();
    while let Some(b) = rest.next() {
        bytes.push(if b == b'%' { digit(rest.next()?)? * 16 + digit(rest.next()?)? } else { b });
    }
    String::from_utf8(bytes).ok()
}
