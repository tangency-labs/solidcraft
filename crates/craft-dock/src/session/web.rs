//! What the session adds on the web binding (docs/docking-protocol.md, "Session › Web token",
//! "Session › Liveness", "Transport › Web"): the origins each page accepts, the bootstrap's
//! contents, the token and its renewal, liveness, and moving a session to another page
//! ("Session › Undocking"). Plain state driven by the caller's clock; `bootstrap` (wasm32) hands
//! the port and the token over in the browser, `page` (wasm32) runs a session in a page, and
//! `moving` (wasm32) carries a guest's state from the page it leaves to the page it moves to.

use std::fmt;
use std::time::Duration;

use web_time::Instant;

#[cfg(target_arch = "wasm32")]
pub mod bootstrap;
#[cfg(target_arch = "wasm32")]
pub mod host;
#[cfg(target_arch = "wasm32")]
pub mod moving;
#[cfg(target_arch = "wasm32")]
pub mod page;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::PROTOCOL;

/// How often the host hands the guest a fresh token (`session.renew`).
pub const RENEW_EVERY: Duration = Duration::from_secs(5 * 60);

/// How long a renewal waits for its answer before it fails and the old token stays: as long as
/// liveness gives a quiet peer.
pub const RENEW_ANSWER_WITHIN: Duration = PING_EVERY.saturating_mul(MISSED_PINGS + 1);

/// How long a side waits on a quiet peer before pinging it, and between pings.
pub const PING_EVERY: Duration = Duration::from_secs(5);

/// Pings left unanswered before the peer counts as gone.
pub const MISSED_PINGS: u32 = 3;

/// The failure code of a hello whose token is missing or not the host's.
pub const BAD_TOKEN: &str = "session.bad_token";

/// The failure code of a hello that does not resume the session the host moves to its page, or
/// resumes one where the host starts a new one.
pub const BAD_RESUME: &str = "session.bad_resume";

/// The method that renews the token.
pub const RENEW: &str = "session.renew";

// ---------------------------------------------------------------------------------------------
// Origins
// ---------------------------------------------------------------------------------------------

/// A web origin as the browser serializes it (`https://fieldcraft.example`,
/// `http://127.0.0.1:8790`): scheme, host and a port other than the scheme's default. It is
/// what `event.origin` holds and what `postMessage` targets, so two origins are the same when
/// their text is. Never `"*"` and never the opaque `"null"`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin(String);

/// Why a text is not an [`Origin`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadOrigin(pub String);

impl fmt::Display for BadOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not a web origin: {}", self.0)
    }
}

impl std::error::Error for BadOrigin {}

impl Origin {
    /// An origin written out (`https://host[:port]`, nothing after it). Scheme and host are
    /// taken in any case and kept in lowercase, a default port is dropped, as browsers do. The host
    /// is a name of letters, digits, dots and hyphens or a bracketed IPv6 address, as the browser
    /// writes it; anything else (a backslash, a wildcard, a port with leading zeros) is refused.
    pub fn parse(text: &str) -> Result<Origin, BadOrigin> {
        let bad = || BadOrigin(text.to_owned());
        let (scheme, authority) = text.split_once("://").ok_or_else(bad)?;
        let scheme = scheme.to_ascii_lowercase();
        let default_port = match scheme.as_str() {
            "https" => "443",
            "http" => "80",
            _ => return Err(bad()),
        };
        let authority = authority.to_ascii_lowercase();
        let (host, port) = match authority.strip_prefix('[') {
            Some(v6) => {
                let (address, after) = v6.split_once(']').ok_or_else(bad)?;
                if address.is_empty() || !address.bytes().all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.') {
                    return Err(bad());
                }
                let port = match after {
                    "" => None,
                    _ => Some(after.strip_prefix(':').ok_or_else(bad)?),
                };
                (&authority[..address.len() + 2], port)
            }
            None => {
                let (host, port) = match authority.split_once(':') {
                    Some((host, port)) => (host, Some(port)),
                    None => (authority.as_str(), None),
                };
                if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
                    return Err(bad());
                }
                (host, port)
            }
        };
        let port = match port {
            None => None,
            Some(p) if p == default_port => None,
            Some(p) if !p.starts_with('0') && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok() => Some(p),
            Some(_) => return Err(bad()),
        };
        Ok(Origin(match port {
            Some(p) => format!("{scheme}://{host}:{p}"),
            None => format!("{scheme}://{host}"),
        }))
    }

    /// The origin of a page's address (`https://host/app/?sample` → `https://host`).
    pub fn of_url(url: &str) -> Result<Origin, BadOrigin> {
        let (scheme, rest) = url.split_once("://").ok_or_else(|| BadOrigin(url.to_owned()))?;
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        Origin::parse(&format!("{scheme}://{}", &rest[..end])).map_err(|_| BadOrigin(url.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

// ---------------------------------------------------------------------------------------------
// Token
// ---------------------------------------------------------------------------------------------

/// The number of random bytes in a token.
pub const TOKEN_BYTES: usize = 32;

/// The session's secret on the web: 32 random bytes, written as 64 lowercase hex digits. Its
/// `Debug` hides it, so it is never logged by accident.
#[derive(Clone)]
pub struct Token([u8; TOKEN_BYTES]);

/// Compared as [`Token::same`] does.
impl PartialEq for Token {
    fn eq(&self, other: &Token) -> bool {
        self.same(other)
    }
}

impl Eq for Token {}

impl Token {
    pub fn from_bytes(bytes: [u8; TOKEN_BYTES]) -> Token {
        Token(bytes)
    }

    /// A token written out; `None` unless it is exactly 64 hex digits.
    pub fn parse(text: &str) -> Option<Token> {
        let digits = text.as_bytes();
        if digits.len() != 2 * TOKEN_BYTES {
            return None;
        }
        let mut bytes = [0u8; TOKEN_BYTES];
        for (byte, pair) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
            let hex = |d: u8| (d as char).to_digit(16);
            let [high, low] = *pair;
            *byte = u8::try_from((hex(high)? << 4) | hex(low)?).ok()?;
        }
        Some(Token(bytes))
    }

    /// The token written out, as it travels.
    pub fn to_text(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Whether `other` is this token, in time that does not depend on where the two first differ.
    pub fn same(&self, other: &Token) -> bool {
        self.0.iter().zip(other.0.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}

impl Serialize for Token {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_text())
    }
}

impl<'de> Deserialize<'de> for Token {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Token, D::Error> {
        let text = String::deserialize(d)?;
        Token::parse(&text).ok_or_else(|| serde::de::Error::custom("a token is 64 hex digits"))
    }
}

// ---------------------------------------------------------------------------------------------
// Bootstrap
// ---------------------------------------------------------------------------------------------

/// The one message the host posts to the guest's window, with the port beside it:
/// `{ craftDock: 2, token }`. To the page a session moves to it also names the session, `resume`,
/// and a second port beside the first: the move's, over which the page the session leaves sends
/// the guest's state ([`Move`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bootstrap {
    #[serde(rename = "craftDock")]
    pub craft_dock: u32,
    pub token: Token,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
}

impl Bootstrap {
    pub fn new(token: Token) -> Bootstrap {
        Bootstrap { craft_dock: PROTOCOL, token, resume: None }
    }

    /// The bootstrap of the page session `session` moves to.
    pub fn resuming(token: Token, session: String) -> Bootstrap {
        Bootstrap { resume: Some(session), ..Bootstrap::new(token) }
    }

    /// The ports beside it: the session's, and the move's when it resumes a session.
    fn ports(&self) -> usize {
        1 + usize::from(self.resume.is_some())
    }
}

/// What the guest takes from a bootstrap: the token, and the session it resumes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    pub token: Token,
    pub resume: Option<String>,
}

/// The host's offer of a move's port to the page a session leaves, posted to its window with the
/// port beside it: `{ craftDock: 2, moving: true }`. The page sends the guest's state over it
/// when the host asks it to move (`undock.out`, `undock.in`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    #[serde(rename = "craftDock")]
    pub craft_dock: u32,
    pub moving: bool,
}

impl Move {
    pub fn new() -> Move {
        Move { craft_dock: PROTOCOL, moving: true }
    }
}

impl Default for Move {
    fn default() -> Move {
        Move::new()
    }
}

/// The name of the window or frame a host opens for the page a session moves to: the page, before
/// it loads its app, asks the host for the app compiled already ([`Compiled`]).
pub const MOVE_TARGET: &str = "craft-dock-move";

/// The compiled app handed from the page a session leaves to the page it moves to, so the new page
/// neither downloads nor compiles it again: `{ craftDock: 2, compiled: step }`.
///
/// - The new page, named [`MOVE_TARGET`], asks its host before it loads its app (`ask`).
/// - The host answers with one end of a fresh channel (`port`), and posts the other end to the page
///   the session leaves (`give`); with no page leaving, it answers `none`.
/// - The page leaving posts `{ module, wasm }` over its end: its `WebAssembly.Module` and the
///   address of the app's file it was compiled from; or `{ wasm: null }` when it cannot.
/// - The new page takes the module when that address is its own app's, and loads its own otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compiled {
    #[serde(rename = "craftDock")]
    pub craft_dock: u32,
    pub compiled: Step,
}

/// A step of handing the compiled app ([`Compiled`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Ask,
    Port,
    Give,
    None,
}

impl Compiled {
    pub fn new(compiled: Step) -> Compiled {
        Compiled { craft_dock: PROTOCOL, compiled }
    }
}

/// The host's reading of a message posted to its page: whether `data` from the guest's window
/// (`from_guest`) at `origin` asks for the compiled app, when it is the guest's at `guest`.
pub fn accept_compiled_ask(from_guest: bool, origin: &str, guest: &Origin, data: &Value) -> bool {
    from_guest && origin == guest.as_str() && serde_json::from_value::<Compiled>(data.clone()).is_ok_and(|c| c == Compiled::new(Step::Ask))
}

/// The page that takes a moved state answers over the move's port: `{ craftDock: 2 }` once it holds
/// the state, with `error` when it could not take it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Taken {
    #[serde(rename = "craftDock")]
    pub craft_dock: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Taken {
    pub fn new(result: std::result::Result<(), String>) -> Taken {
        Taken { craft_dock: PROTOCOL, error: result.err() }
    }

    /// The answer it carries; an answer of another protocol version is no answer.
    pub fn result(self) -> std::result::Result<(), String> {
        match (self.craft_dock, self.error) {
            (PROTOCOL, None) => Ok(()),
            (PROTOCOL, Some(error)) => Err(error),
            (other, _) => Err(format!("an answer of docking protocol {other}")),
        }
    }
}

/// The guest page's ask for its bootstrap, posted to its parent (or, in a window of its own, its
/// opener) once it listens: `{ craftDock: 2 }` and nothing else. A wasm page listens long after its `iframe` has loaded, so the host waits
/// for the ask instead of posting at `load`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ready {
    #[serde(rename = "craftDock")]
    pub craft_dock: u32,
}

impl Ready {
    pub fn new() -> Ready {
        Ready { craft_dock: PROTOCOL }
    }
}

impl Default for Ready {
    fn default() -> Ready {
        Ready::new()
    }
}

/// The host's check of a message posted to its window: whether it is the guest page's
/// [`Ready`], posted from the guest's `iframe` (`from_frame`: `event.source` is its window) at
/// the guest's origin.
pub fn accept_ready(from_frame: bool, origin: &str, guest: &Origin, data: &Value) -> bool {
    from_frame && origin == guest.as_str() && serde_json::from_value::<Ready>(data.clone()).is_ok_and(|r| r.craft_dock == PROTOCOL)
}

/// How far a guest page's app has loaded, posted to its parent before it can ask for its
/// bootstrap: `{ craftDock: 2, loading: { done, total? } }`, in bytes of its app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loading {
    #[serde(rename = "craftDock")]
    pub craft_dock: u32,
    pub loading: Loaded,
}

/// The bytes a page has of its app, and the whole when known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loaded {
    pub done: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
}

/// The host's reading of a message posted to its page: `data` from the guest's frame (`from_frame`)
/// at `origin` says how far the guest's page has loaded, when it is the guest's at `guest`.
pub fn accept_loading(from_frame: bool, origin: &str, guest: &Origin, data: &Value) -> Option<Loaded> {
    let loading = serde_json::from_value::<Loading>(data.clone()).ok()?;
    (from_frame && origin == guest.as_str() && loading.craft_dock == PROTOCOL).then_some(loading.loading)
}

/// Why the guest ignored a message posted to its window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ignored {
    /// Not posted by the window that docks this page.
    NotFromHost,
    /// Posted from an origin this page does not accept as its host.
    OriginNotAccepted(String),
    /// Not a bootstrap of this protocol version, or not its ports beside it.
    NotABootstrap,
    /// Not a move's offer of this protocol version with one port beside it.
    NotAMove,
}

/// A message posted to the guest's window, as the guest's checks see it.
#[derive(Debug, Clone)]
pub struct Posted<'a> {
    /// `event.source` is the window that docks this page: its parent while it is framed
    /// (`window.parent !== window`), else its opener (a window of its own the host opened).
    pub from_host: bool,
    /// `event.origin`.
    pub origin: &'a str,
    pub data: &'a Value,
    /// `event.ports.length`.
    pub ports: usize,
}

/// The guest's check of a message posted to its window: the bootstrap's token and the session it
/// resumes when the message is a bootstrap from its host's window at one of `hosts` with its ports
/// beside it, else why it is ignored.
pub fn accept_bootstrap(posted: &Posted<'_>, hosts: &[Origin]) -> Result<Accepted, Ignored> {
    from_host(posted, hosts)?;
    match serde_json::from_value::<Bootstrap>(posted.data.clone()) {
        Ok(b) if b.craft_dock == PROTOCOL && posted.ports == b.ports() => Ok(Accepted { token: b.token, resume: b.resume }),
        _ => Err(Ignored::NotABootstrap),
    }
}

/// The guest's check of a message posted to its window once docked: whether it is the host's
/// offer of a move's port ([`Move`]), from its host's window at one of `hosts`, with one port.
pub fn accept_move(posted: &Posted<'_>, hosts: &[Origin]) -> Result<(), Ignored> {
    from_host(posted, hosts)?;
    match serde_json::from_value::<Move>(posted.data.clone()) {
        Ok(m) if m.craft_dock == PROTOCOL && m.moving && posted.ports == 1 => Ok(()),
        _ => Err(Ignored::NotAMove),
    }
}

/// Whether a message was posted by the host's window at one of `hosts`.
fn from_host(posted: &Posted<'_>, hosts: &[Origin]) -> Result<(), Ignored> {
    if !posted.from_host {
        return Err(Ignored::NotFromHost);
    }
    if !hosts.iter().any(|h| h.as_str() == posted.origin) {
        return Err(Ignored::OriginNotAccepted(posted.origin.to_owned()));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Token renewal
// ---------------------------------------------------------------------------------------------

/// `session.renew`'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Renew {
    pub token: Token,
}

/// The host's tokens for one guest: the one in force and, while a renewal waits for its
/// answer, the fresh one. The old token stops being accepted at the answer; a renewal that
/// fails leaves it in force.
#[derive(Debug)]
pub struct HostTokens {
    current: Token,
    pending: Option<Token>,
    renewed_at: Instant,
}

impl HostTokens {
    /// `token`, posted in the bootstrap at `now`.
    pub fn new(token: Token, now: Instant) -> HostTokens {
        HostTokens { current: token, pending: None, renewed_at: now }
    }

    /// Whether a hello's token (`None`: it had none) is one the host accepts: the one in force,
    /// or the fresh one a renewal sent.
    pub fn accepts(&self, presented: Option<&Token>) -> bool {
        presented.is_some_and(|p| self.current.same(p) || self.pending.as_ref().is_some_and(|t| t.same(p)))
    }

    /// When the renewals next have something to do: the next renewal, or, while one waits, the
    /// moment it fails ([`RENEW_ANSWER_WITHIN`]).
    pub fn next(&self) -> Instant {
        self.renewed_at + if self.pending.is_some() { RENEW_ANSWER_WITHIN } else { RENEW_EVERY }
    }

    /// Whether a renewal is due at `now`: [`RENEW_EVERY`] since the last began, and none waiting.
    pub fn renewal_due(&self, now: Instant) -> bool {
        self.pending.is_none() && now >= self.next()
    }

    /// Whether the renewal waiting at `now` has gone unanswered too long.
    pub fn renewal_overdue(&self, now: Instant) -> bool {
        self.pending.is_some() && now >= self.next()
    }

    /// No fresh token could be made at `now`: the old one stays, and the next renewal is
    /// [`RENEW_EVERY`] away.
    pub fn postpone(&mut self, now: Instant) {
        self.renewed_at = now;
    }

    /// Begin a renewal with `fresh` at `now`: the parameters of the `session.renew` to send.
    pub fn renew(&mut self, fresh: Token, now: Instant) -> Renew {
        self.pending = Some(fresh.clone());
        self.renewed_at = now;
        Renew { token: fresh }
    }

    /// The guest answered the renewal that carried `token`: it is in force, the old one is no
    /// longer accepted. An answer to a renewal that already failed changes nothing.
    pub fn renewed(&mut self, token: &Token) {
        if self.pending.as_ref().is_some_and(|pending| pending.same(token)) {
            self.current = token.clone();
            self.pending = None;
        }
    }

    /// The renewal failed (an error, no answer in time): the old token stays in force and the
    /// fresh one is dropped.
    pub fn renewal_failed(&mut self) {
        self.pending = None;
    }
}

// ---------------------------------------------------------------------------------------------
// Liveness
// ---------------------------------------------------------------------------------------------

/// What liveness asks of the session at a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beat {
    /// Nothing to do until [`Liveness::next`].
    Wait,
    /// Send a `session.ping`.
    Ping,
    /// [`MISSED_PINGS`] pings went unanswered: the peer is gone.
    Gone,
}

/// One side's view of whether the other is still there. The browser does not say when the page
/// at the other end of a port goes, so each side pings a quiet peer every [`PING_EVERY`]; any
/// message from the peer, a ping's answer among them, counts as hearing from it.
#[derive(Debug, Clone)]
pub struct Liveness {
    heard_at: Instant,
    pinged_at: Option<Instant>,
    unanswered: u32,
}

impl Liveness {
    /// A peer last heard from at `now` (the session's start).
    pub fn new(now: Instant) -> Liveness {
        Liveness { heard_at: now, pinged_at: None, unanswered: 0 }
    }

    /// A message came from the peer at `now`.
    pub fn heard(&mut self, now: Instant) {
        self.heard_at = self.heard_at.max(now);
        self.pinged_at = None;
        self.unanswered = 0;
    }

    /// When liveness next has something to do: the next ping, or the moment the last one counts
    /// as unanswered.
    pub fn next(&self) -> Instant {
        self.pinged_at.unwrap_or(self.heard_at) + PING_EVERY
    }

    /// What to do at `now`. A [`Beat::Ping`] is counted as sent.
    pub fn tick(&mut self, now: Instant) -> Beat {
        if now < self.next() {
            return Beat::Wait;
        }
        if self.unanswered >= MISSED_PINGS {
            return Beat::Gone;
        }
        self.unanswered += 1;
        self.pinged_at = Some(now);
        Beat::Ping
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn origin(text: &str) -> Origin {
        Origin::parse(text).unwrap()
    }

    fn token(byte: u8) -> Token {
        Token::from_bytes([byte; TOKEN_BYTES])
    }

    fn posted<'a>(from_host: bool, origin: &'a str, data: &'a Value, ports: usize) -> Posted<'a> {
        Posted { from_host, origin, data, ports }
    }

    /// `s` seconds after one start shared by the tests.
    fn secs(s: u64) -> Instant {
        static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
        *START + Duration::from_secs(s)
    }

    /// Origins compare as the browser serializes them; wildcards, paths and other schemes are refused.
    #[test]
    fn origins_are_the_browsers_serialization() {
        assert_eq!(origin("HTTPS://FieldCraft.Example:443").as_str(), "https://fieldcraft.example");
        assert_eq!(origin("http://127.0.0.1:8790").as_str(), "http://127.0.0.1:8790");
        assert_eq!(origin("http://[::1]:80").as_str(), "http://[::1]");
        assert_eq!(Origin::of_url("https://tangency-labs.github.io/fieldcraft/app/?sample").unwrap(), origin("https://tangency-labs.github.io"));
        for bad in [
            "*",
            "null",
            "https://*.example",
            "https://host/",
            "https://host/app",
            "ftp://host",
            "https://",
            "https://user@host",
            "https://host:",
            "https://host:99999",
            "https://host:0443",
            "https://a.example\\x.b",
            "https://a.example:80:80",
            "https://[::1",
            "host",
        ] {
            assert!(Origin::parse(bad).is_err(), "{bad}");
        }
    }

    /// The guest takes a bootstrap only from its host's window, at an accepted origin, of this version, with one port.
    #[test]
    fn the_guest_accepts_only_its_hosts_bootstrap_from_an_accepted_origin() {
        let hosts = [origin("https://app.solidcraft.io")];
        let data = serde_json::to_value(Bootstrap::new(token(7))).unwrap();
        let new = Ok(Accepted { token: token(7), resume: None });
        assert_eq!(accept_bootstrap(&posted(true, "https://app.solidcraft.io", &data, 1), &hosts), new);
        assert_eq!(accept_bootstrap(&posted(false, "https://app.solidcraft.io", &data, 1), &hosts), Err(Ignored::NotFromHost));
        assert_eq!(
            accept_bootstrap(&posted(true, "https://evil.example", &data, 1), &hosts),
            Err(Ignored::OriginNotAccepted("https://evil.example".to_owned()))
        );
        // A subdomain or another port is another origin.
        assert!(accept_bootstrap(&posted(true, "https://app.solidcraft.io:8443", &data, 1), &hosts).is_err());
        assert!(accept_bootstrap(&posted(true, "https://x.app.solidcraft.io", &data, 1), &hosts).is_err());
        assert_eq!(accept_bootstrap(&posted(true, "https://app.solidcraft.io", &data, 0), &hosts), Err(Ignored::NotABootstrap));
        assert_eq!(accept_bootstrap(&posted(true, "https://app.solidcraft.io", &data, 2), &hosts), Err(Ignored::NotABootstrap));
        for other in [json!({"craftDock": 1, "token": token(7)}), json!({"craftDock": 2, "token": "short"}), json!({"craftDock": 2}), json!("hello")]
        {
            assert_eq!(accept_bootstrap(&posted(true, "https://app.solidcraft.io", &other, 1), &hosts), Err(Ignored::NotABootstrap));
        }
        assert_eq!(data, json!({"craftDock": 2, "token": "07".repeat(TOKEN_BYTES)}));
    }

    /// The page a session moves to takes the session it resumes, with the move's port beside the
    /// session's; a resuming bootstrap with one port, or a new one with two, is not a bootstrap.
    #[test]
    fn a_resuming_bootstrap_carries_the_session_and_the_moves_port() {
        let hosts = [origin("https://app.solidcraft.io")];
        let data = serde_json::to_value(Bootstrap::resuming(token(7), "fieldcraft-1".into())).unwrap();
        assert_eq!(data, json!({"craftDock": 2, "token": "07".repeat(TOKEN_BYTES), "resume": "fieldcraft-1"}));
        let resumed = Ok(Accepted { token: token(7), resume: Some("fieldcraft-1".into()) });
        assert_eq!(accept_bootstrap(&posted(true, "https://app.solidcraft.io", &data, 2), &hosts), resumed);
        assert_eq!(accept_bootstrap(&posted(true, "https://app.solidcraft.io", &data, 1), &hosts), Err(Ignored::NotABootstrap));
        let new = serde_json::to_value(Bootstrap::new(token(7))).unwrap();
        assert_eq!(accept_bootstrap(&posted(true, "https://app.solidcraft.io", &new, 2), &hosts), Err(Ignored::NotABootstrap));
    }

    /// A move's port is taken only from the host's window at an accepted origin, alone, as a move
    /// of this version; a bootstrap is not a move, nor a move a bootstrap.
    #[test]
    fn the_guest_takes_a_moves_port_only_from_its_host() {
        let hosts = [origin("https://app.solidcraft.io")];
        let offer = serde_json::to_value(Move::new()).unwrap();
        assert_eq!(offer, json!({"craftDock": 2, "moving": true}));
        assert_eq!(accept_move(&posted(true, "https://app.solidcraft.io", &offer, 1), &hosts), Ok(()));
        assert_eq!(accept_move(&posted(false, "https://app.solidcraft.io", &offer, 1), &hosts), Err(Ignored::NotFromHost));
        assert!(matches!(accept_move(&posted(true, "https://evil.example", &offer, 1), &hosts), Err(Ignored::OriginNotAccepted(_))));
        assert_eq!(accept_move(&posted(true, "https://app.solidcraft.io", &offer, 0), &hosts), Err(Ignored::NotAMove));
        assert_eq!(accept_move(&posted(true, "https://app.solidcraft.io", &offer, 2), &hosts), Err(Ignored::NotAMove));
        let bootstrap = serde_json::to_value(Bootstrap::new(token(1))).unwrap();
        assert_eq!(accept_move(&posted(true, "https://app.solidcraft.io", &bootstrap, 1), &hosts), Err(Ignored::NotAMove));
        assert_eq!(accept_bootstrap(&posted(true, "https://app.solidcraft.io", &offer, 1), &hosts), Err(Ignored::NotABootstrap));
        for other in
            [json!({"craftDock": 2, "moving": false}), json!({"craftDock": 1, "moving": true}), json!({"craftDock": 2, "moving": true, "token": "x"})]
        {
            assert_eq!(accept_move(&posted(true, "https://app.solidcraft.io", &other, 1), &hosts), Err(Ignored::NotAMove), "{other}");
        }
    }

    /// The taking page's answer reads back as taken or as its error; another version's is refused.
    #[test]
    fn the_taking_pages_answer_says_whether_it_took_the_state() {
        assert_eq!(serde_json::to_value(Taken::new(Ok(()))).unwrap(), json!({"craftDock": 2}));
        assert_eq!(serde_json::to_value(Taken::new(Err("full".into()))).unwrap(), json!({"craftDock": 2, "error": "full"}));
        assert_eq!(Taken::new(Ok(())).result(), Ok(()));
        assert_eq!(Taken::new(Err("full".into())).result(), Err("full".into()));
        assert!(Taken { craft_dock: 1, error: None }.result().is_err());
    }

    /// The host answers a ready only from its guest's frame at the guest's origin.
    #[test]
    fn the_host_answers_only_its_guests_ready() {
        let guest = origin("https://tangency-labs.github.io");
        let ready = serde_json::to_value(Ready::new()).unwrap();
        assert_eq!(ready, json!({"craftDock": 2}));
        assert!(accept_ready(true, "https://tangency-labs.github.io", &guest, &ready));
        assert!(!accept_ready(false, "https://tangency-labs.github.io", &guest, &ready));
        assert!(!accept_ready(true, "https://evil.example", &guest, &ready));
        assert!(!accept_ready(true, "https://tangency-labs.github.io", &guest, &json!({"craftDock": 1})));
        assert!(!accept_ready(true, "https://tangency-labs.github.io", &guest, &json!("ready")));
        let bootstrap = serde_json::to_value(Bootstrap::new(token(1))).unwrap();
        assert!(!accept_ready(true, "https://tangency-labs.github.io", &guest, &bootstrap), "a bootstrap is not an ask");
    }

    /// A token reads back from its text, matches only itself and never shows in a log.
    #[test]
    fn tokens_travel_as_hex_and_hide_in_logs() {
        let t = Token::from_bytes(std::array::from_fn(|i| i as u8 * 8));
        assert_eq!(Token::parse(&t.to_text()), Some(t.clone()));
        assert_eq!(Token::parse(&t.to_text().to_uppercase()), Some(t.clone()));
        assert!(!t.same(&token(0)) && Token::parse("").is_none() && Token::parse(&t.to_text()[1..]).is_none());
        assert_eq!(format!("{t:?}"), "Token(..)");
    }

    /// The old token is accepted until the renewal's answer and not after; a failed renewal keeps it.
    #[test]
    fn the_old_token_stops_at_the_renewals_answer() {
        let (old, fresh) = (token(1), token(2));
        let mut tokens = HostTokens::new(token(1), secs(0));
        assert!(tokens.accepts(Some(&old)) && !tokens.accepts(Some(&fresh)) && !tokens.accepts(None));
        assert!(!tokens.renewal_due(secs(299)) && tokens.renewal_due(secs(300)));
        assert_eq!(tokens.renew(token(2), secs(300)), Renew { token: token(2) });
        assert!(!tokens.renewal_due(secs(900)), "one renewal at a time");
        assert!(tokens.accepts(Some(&old)) && tokens.accepts(Some(&fresh)));
        tokens.renewed(&token(9));
        assert!(tokens.accepts(Some(&old)), "an answer to another renewal changes nothing");
        tokens.renewed(&fresh);
        assert!(!tokens.accepts(Some(&old)) && tokens.accepts(Some(&fresh)));
        assert!(!tokens.renewal_due(secs(599)) && tokens.renewal_due(secs(600)));

        tokens.renew(token(3), secs(600));
        tokens.renewal_failed();
        assert!(tokens.accepts(Some(&fresh)) && !tokens.accepts(Some(&token(3))));
        tokens.renew(token(4), secs(900));
        assert!(!tokens.renewal_overdue(secs(919)) && tokens.renewal_overdue(secs(920)), "unanswered for as long as liveness waits");
        assert_eq!(serde_json::to_value(Renew { token: token(3) }).unwrap(), json!({"token": "03".repeat(TOKEN_BYTES)}));
    }

    /// A quiet peer is pinged every 5 s; three pings unanswered and it is gone; hearing from it resets.
    #[test]
    fn three_unanswered_pings_mean_gone() {
        let mut live = Liveness::new(secs(0));
        assert_eq!(live.tick(secs(4)), Beat::Wait);
        live.heard(secs(3));
        assert_eq!(live.tick(secs(7)), Beat::Wait, "quiet only 5 s after the last message");
        assert_eq!(live.tick(secs(8)), Beat::Ping);
        assert_eq!(live.tick(secs(12)), Beat::Wait);
        assert_eq!(live.tick(secs(13)), Beat::Ping);
        assert_eq!(live.tick(secs(18)), Beat::Ping);
        assert_eq!(live.next(), secs(23));
        assert_eq!(live.tick(secs(22)), Beat::Wait, "the third ping has its full 5 s");
        assert_eq!(live.tick(secs(23)), Beat::Gone);

        let mut live = Liveness::new(secs(0));
        assert_eq!(live.tick(secs(5)), Beat::Ping);
        assert_eq!(live.tick(secs(10)), Beat::Ping);
        live.heard(secs(11));
        assert_eq!(live.tick(secs(15)), Beat::Wait);
        assert_eq!(live.tick(secs(16)), Beat::Ping);
    }
}
