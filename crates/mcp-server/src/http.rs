//! Local loopback MCP Streamable HTTP transport (`POST /mcp`, `GET /mcp`, `DELETE /mcp`).
//!
//! Zero external HTTP dependencies: built directly on [`std::net::TcpListener`] with strict
//! security defaults:
//! - Loopback-only binding (`127.0.0.1` / `[::1]`).
//! - Mandatory `Authorization: Bearer <token>` verified in constant time.
//! - DNS rebinding protection: rejects non-loopback `Host` and `Origin` headers.
//! - Bounded header and body sizes (16 MiB default), bounded concurrent connections and sessions.
//! - FIFO dispatch on the calling thread. Clients share one warm server by default, or
//!   each get their own server with [`Server::serve_http_sessions`].

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::server::{MAX_BATCH, PARSE_ERROR, Server, Tools, cancelled_from_params, error as rpc_error};

/// Canonical MCP Streamable HTTP endpoint path.
pub const MCP_PATH: &str = "/mcp";
/// Default maximum HTTP request body size (16 MiB).
pub const DEFAULT_MAX_BODY: usize = 16 << 20;
/// Default maximum concurrent HTTP TCP connections.
pub const DEFAULT_MAX_CONNECTIONS: usize = 64;
/// Default maximum active `Mcp-Session-Id` sessions tracked concurrently.
pub const DEFAULT_MAX_SESSIONS: usize = 256;

const MAX_HEADER_LINE: usize = 8 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_HEADERS: usize = 128;
const MAX_CHUNKS: usize = 65_536;
const MAX_CHUNK_LINE: usize = 128;
const MAX_TRAILER_LINES: usize = 64;
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const SESSION_IDLE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const STOP_POLL: Duration = Duration::from_millis(50);
const ACCEPT_POLL: Duration = Duration::from_millis(5);
const ACCEPT_ERROR_DELAY: Duration = Duration::from_millis(100);
// Give idle connections time to release their file handles, but report a permanently broken
// listener instead of retrying it forever.
const MAX_ACCEPT_ERRORS: usize = 600;

/// Type alias for an optional cryptographically random session ID generator.
pub type SessionIdGenerator = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// Configuration for [`Server::serve_http`] and [`Server::serve_http_listener`].
#[derive(Clone)]
pub struct HttpConfig {
    /// Mandatory bearer token required in `Authorization: Bearer <token>`.
    pub token: String,
    /// Maximum JSON-RPC request body size in bytes (default: 16 MiB).
    pub max_body: usize,
    /// Maximum concurrent TCP connections served at once (default: 64).
    pub max_connections: usize,
    /// Maximum active `Mcp-Session-Id` entries tracked at once (default: 256).
    pub max_sessions: usize,
    /// Shutdown signal. Setting this to `true` stops the listener and drains cleanly.
    pub shutdown: Arc<AtomicBool>,
    /// Optional generator for `Mcp-Session-Id` values.
    pub session_id_generator: Option<SessionIdGenerator>,
    /// Tests: while set, every thread the server asks for is refused, as at the operating
    /// system's thread limit.
    #[cfg(test)]
    refuse_threads: Arc<AtomicBool>,
    #[cfg(test)]
    accept_errors: Arc<AtomicUsize>,
    #[cfg(test)]
    accept_error_delay: Duration,
}

impl fmt::Debug for HttpConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpConfig")
            .field("token", &"[REDACTED]")
            .field("max_body", &self.max_body)
            .field("max_connections", &self.max_connections)
            .field("max_sessions", &self.max_sessions)
            .field("shutdown", &self.shutdown.load(Ordering::Relaxed))
            .finish()
    }
}

impl HttpConfig {
    /// New HTTP transport configuration with `token` and safe defaults.
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: token.into(),
            max_body: DEFAULT_MAX_BODY,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            max_sessions: DEFAULT_MAX_SESSIONS,
            shutdown: Arc::new(AtomicBool::new(false)),
            session_id_generator: None,
            #[cfg(test)]
            refuse_threads: Arc::new(AtomicBool::new(false)),
            #[cfg(test)]
            accept_errors: Arc::new(AtomicUsize::new(0)),
            #[cfg(test)]
            accept_error_delay: ACCEPT_ERROR_DELAY,
        }
    }

    pub fn with_max_body(mut self, max_body: usize) -> Self {
        self.max_body = max_body;
        self
    }

    pub fn with_max_connections(mut self, max_connections: usize) -> Self {
        self.max_connections = max_connections;
        self
    }

    pub fn with_max_sessions(mut self, max_sessions: usize) -> Self {
        self.max_sessions = max_sessions;
        self
    }

    pub fn with_shutdown(mut self, shutdown: Arc<AtomicBool>) -> Self {
        self.shutdown = shutdown;
        self
    }

    pub fn with_session_id_generator(mut self, generator: impl Fn() -> Option<String> + Send + Sync + 'static) -> Self {
        self.session_id_generator = Some(Arc::new(generator));
        self
    }

    /// Validate that the configuration is safe to serve.
    pub fn validate(&self) -> io::Result<()> {
        if self.token.is_empty() || !self.token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "MCP HTTP bearer token must be non-empty printable ASCII without whitespace"));
        }
        if self.max_body == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "max_body must be positive"));
        }
        if self.max_connections == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "max_connections must be positive"));
        }
        if self.max_sessions == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "max_sessions must be positive"));
        }
        Ok(())
    }
}

/// Handle to stop a running MCP HTTP server cleanly.
#[derive(Clone, Debug)]
pub struct HttpStop {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
}

impl HttpStop {
    pub fn new(addr: SocketAddr, shutdown: Arc<AtomicBool>) -> Self {
        Self { addr, shutdown }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn shutdown_flag(&self) -> &Arc<AtomicBool> {
        &self.shutdown
    }

    /// Signal the server to stop accepting new connections and exit cleanly.
    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }
}

/// Parse an `--http` bind address, rejecting any non-loopback address.
///
/// Accepts `127.0.0.1:PORT`, `[::1]:PORT`, any `127.x.y.z:PORT`, or `localhost:PORT`
/// (mapped directly to `127.0.0.1:PORT`). Port `0` selects an ephemeral port.
pub fn parse_loopback_addr(raw: &str) -> Result<SocketAddr, String> {
    let trimmed = raw.trim();
    if let Some((host, port_str)) = trimmed.rsplit_once(':')
        && host.eq_ignore_ascii_case("localhost")
    {
        let port = port_str
            .parse::<u16>()
            .map_err(|_| format!("invalid --http address `{raw}`: expected a loopback HOST:PORT such as 127.0.0.1:8765 or 127.0.0.1:0"))?;
        return Ok(SocketAddr::from(([127, 0, 0, 1], port)));
    }
    let addr = trimmed
        .parse::<SocketAddr>()
        .map_err(|_| format!("invalid --http address `{raw}`: expected a loopback HOST:PORT such as 127.0.0.1:8765, 127.0.0.1:0, or [::1]:8765"))?;
    if !addr.ip().is_loopback() {
        return Err(format!(
            "refusing to bind MCP HTTP server to non-loopback address {addr}: only loopback addresses (127.0.0.1 or [::1]) are permitted"
        ));
    }
    Ok(addr)
}

/// Bind a [`TcpListener`] on `addr`, refusing any non-loopback address.
pub fn bind_loopback(addr: SocketAddr) -> io::Result<TcpListener> {
    if !addr.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing to bind MCP HTTP server to non-loopback address {addr}: only loopback addresses (127.0.0.1 or [::1]) are permitted"),
        ));
    }
    let listener = TcpListener::bind(addr)?;
    let local = listener.local_addr()?;
    if !local.ip().is_loopback() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("refusing to serve MCP HTTP on non-loopback address {local}")));
    }
    Ok(listener)
}

/// Canonical Streamable HTTP endpoint URL for a bound loopback socket address.
pub fn endpoint_url(addr: SocketAddr) -> String {
    match addr {
        SocketAddr::V4(v4) => format!("http://{}:{}{MCP_PATH}", v4.ip(), v4.port()),
        SocketAddr::V6(v6) => format!("http://[{}]:{}{MCP_PATH}", v6.ip(), v6.port()),
    }
}

/// Constant-time token comparison.
pub fn tokens_match(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b.iter()).fold(0u8, |acc, (&x, &y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

/// Whether an HTTP `Origin` header identifies a loopback origin (`http://` or `https://` to
/// `localhost`, `127.x.y.z`, or `[::1]`, with optional port and no path/userinfo).
pub fn is_loopback_origin(origin: &str) -> bool {
    let rest = if origin.len() >= 7 && origin.is_char_boundary(7) && origin[..7].eq_ignore_ascii_case("http://") {
        &origin[7..]
    } else if origin.len() >= 8 && origin.is_char_boundary(8) && origin[..8].eq_ignore_ascii_case("https://") {
        &origin[8..]
    } else {
        return false;
    };
    if rest.is_empty() || rest.bytes().any(|b| matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\') || b.is_ascii_whitespace()) {
        return false;
    }
    is_loopback_host_port(rest)
}

/// Whether an HTTP `Host` header value (or origin authority) names a loopback host with an
/// optional valid TCP port.
pub fn is_loopback_host_port(authority: &str) -> bool {
    if authority.is_empty() || authority.bytes().any(|b| b.is_ascii_whitespace() || !b.is_ascii()) {
        return false;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let Some((ip_str, after)) = rest.split_once(']') else {
            return false;
        };
        if !valid_optional_port(after) {
            return false;
        }
        return ip_str.parse::<Ipv6Addr>().is_ok_and(|ip| ip.is_loopback());
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) => {
            if h.contains(':') || !valid_port_digits(port) {
                return false;
            }
            h
        }
        None => authority,
    };
    host.eq_ignore_ascii_case("localhost") || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
}

fn valid_optional_port(after: &str) -> bool {
    if after.is_empty() {
        return true;
    }
    after.strip_prefix(':').is_some_and(valid_port_digits)
}

fn valid_port_digits(port: &str) -> bool {
    !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok()
}

/// Fallback 32-byte hex session ID generator using OS-seeded `RandomState` hashers.
fn fallback_session_id() -> Option<String> {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0u128, |d| d.as_nanos());
    let mut out = String::with_capacity(64);
    for lane in 0..4u64 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(lane);
        h.write_u64(seq);
        h.write_u32(pid);
        h.write_u128(nanos);
        let word = h.finish();
        for b in word.to_le_bytes() {
            let _ = fmt::Write::write_fmt(&mut out, format_args!("{b:02x}"));
        }
    }
    Some(out)
}

struct SessionActivity {
    last_used: Instant,
    // Includes both jobs waiting behind another client and calls running on the dispatch thread.
    pending: usize,
}

impl SessionActivity {
    fn live(&self, now: Instant, idle: Duration) -> bool {
        self.pending != 0 || now.saturating_duration_since(self.last_used) < idle
    }
}

struct SessionStore {
    sessions: HashMap<String, SessionActivity>,
    max_sessions: usize,
    generator: Option<SessionIdGenerator>,
}

impl SessionStore {
    fn new(max_sessions: usize, generator: Option<SessionIdGenerator>) -> Self {
        Self { sessions: HashMap::new(), max_sessions, generator }
    }

    /// A new session's id; `None` only when no id could be generated. A full store first drops
    /// the sessions unused for [`SESSION_IDLE_TTL`]. When none is that old, the session unused
    /// the longest gives its seat: its client, if it is still there, reads `404` on its next
    /// request and initializes again, as it does for any session the server has ended. Turning
    /// the new client away instead kept every client out for up to a day once `max_sessions`
    /// clients had come and gone without a `DELETE`.
    fn create(&mut self) -> Option<String> {
        if self.sessions.len() >= self.max_sessions {
            self.expire(SESSION_IDLE_TTL);
        }
        for _ in 0..8 {
            let candidate = match &self.generator {
                Some(gen_fn) => gen_fn()?,
                None => fallback_session_id()?,
            };
            if candidate.is_empty() || !candidate.bytes().all(|b| b.is_ascii_graphic()) {
                continue;
            }
            if !self.sessions.contains_key(&candidate) {
                if self.sessions.len() >= self.max_sessions {
                    let longest_unused = self.sessions.iter().min_by_key(|(_, activity)| activity.last_used).map(|(id, _)| id.clone());
                    if let Some(id) = longest_unused {
                        self.sessions.remove(&id);
                    }
                }
                self.sessions.insert(candidate.clone(), SessionActivity { last_used: Instant::now(), pending: 0 });
                return Some(candidate);
            }
        }
        None
    }

    fn expire(&mut self, idle: Duration) {
        let now = Instant::now();
        self.sessions.retain(|_, activity| activity.live(now, idle));
    }

    fn accepts(&self, id: &str, idle: Duration) -> bool {
        self.sessions.get(id).is_some_and(|activity| activity.live(Instant::now(), idle))
    }

    fn reserve(&mut self, id: &str, idle: Duration) -> bool {
        let Some(activity) = self.sessions.get_mut(id) else { return false };
        if !activity.live(Instant::now(), idle) {
            return false;
        }
        // Each connection can have at most one outstanding job.
        activity.pending += 1;
        true
    }

    fn finish(&mut self, id: &str) {
        // DELETE can remove a session while a call is running. Never recreate it here.
        if let Some(activity) = self.sessions.get_mut(id) {
            activity.pending = activity.pending.saturating_sub(1);
            activity.last_used = Instant::now();
        }
    }

    fn touch(&mut self, id: &str) -> bool {
        if let Some(activity) = self.sessions.get_mut(id) {
            activity.last_used = Instant::now();
            true
        } else {
            false
        }
    }

    fn remove(&mut self, id: &str) -> bool {
        self.sessions.remove(id).is_some()
    }
}

#[derive(Default)]
struct ActiveStreams {
    next_id: AtomicU64,
    streams: Mutex<Vec<(u64, TcpStream)>>,
}

impl ActiveStreams {
    fn lock(&self) -> MutexGuard<'_, Vec<(u64, TcpStream)>> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn insert(&self, stream: &TcpStream) -> io::Result<u64> {
        let cloned = stream.try_clone()?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.lock().push((id, cloned));
        Ok(id)
    }

    fn remove(&self, id: u64) {
        self.lock().retain(|(entry_id, _)| *entry_id != id);
    }

    fn close_all(&self) {
        for (_, stream) in self.lock().drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

struct ConnectionGuard<'a> {
    shared: &'a HttpShared,
    stream_id: u64,
}

impl Drop for ConnectionGuard<'_> {
    fn drop(&mut self) {
        self.shared.open_connections.fetch_sub(1, Ordering::Relaxed);
        self.shared.active_streams.remove(self.stream_id);
    }
}

struct HttpShared {
    token: String,
    max_body: usize,
    max_connections: usize,
    shutdown: Arc<AtomicBool>,
    sessions: Mutex<SessionStore>,
    design_idle: Option<Duration>,
    open_connections: AtomicUsize,
    active_streams: ActiveStreams,
    flights: Mutex<Vec<Flight>>,
    #[cfg(test)]
    refuse_threads: Arc<AtomicBool>,
    #[cfg(test)]
    accept_errors: Arc<AtomicUsize>,
    #[cfg(test)]
    accept_error_delay: Duration,
}

/// A request admitted and not yet answered. The dispatch thread is busy with a call until it
/// ends, so `notifications/cancelled` reaches it here, on the connection that brought it.
struct Flight {
    session_id: Option<String>,
    /// The ids of the message's requests (several in a batch).
    ids: Vec<Value>,
    cancel: Arc<AtomicBool>,
}

/// Takes a request off the list when its connection is done with it.
struct FlightGuard<'a> {
    shared: &'a HttpShared,
    cancel: Arc<AtomicBool>,
}

impl Drop for FlightGuard<'_> {
    fn drop(&mut self) {
        self.shared.flights().retain(|f| !Arc::ptr_eq(&f.cancel, &self.cancel));
    }
}

impl HttpShared {
    fn sessions(&self) -> MutexGuard<'_, SessionStore> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn flights(&self) -> MutexGuard<'_, Vec<Flight>> {
        self.flights.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Set the flags of the session's requests that `message` cancels, then list its own requests.
    fn admit(&self, session_id: Option<&str>, message: &Value) -> FlightGuard<'_> {
        // A batch too large is refused as a whole, so nothing in it cancels anything.
        let messages = message.as_array().map_or_else(|| std::slice::from_ref(message), |b| if b.len() > MAX_BATCH { &[] } else { b.as_slice() });
        let mut ids = Vec::new();
        let mut flights = self.flights();
        for m in messages {
            if let Some(id) = m.get("id") {
                if m.get("method").is_some() {
                    ids.push(id.clone());
                }
            } else if m.get("method").and_then(Value::as_str) == Some("notifications/cancelled")
                && let Some(cancelled) = m.get("params").and_then(cancelled_from_params)
            {
                for f in flights.iter().filter(|f| f.session_id.as_deref() == session_id && f.ids.contains(&cancelled.request_id)) {
                    f.cancel.store(true, Ordering::SeqCst);
                }
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        if !ids.is_empty() {
            flights.push(Flight { session_id: session_id.map(str::to_owned), ids, cancel: Arc::clone(&cancel) });
        }
        FlightGuard { shared: self, cancel }
    }

    fn accepts_session(&self, id: &str) -> bool {
        let mut store = self.sessions();
        // In separate-design mode only dispatch refreshes a session. A malformed request
        // or a request between timer ticks must not keep an abandoned design alive.
        match self.design_idle {
            Some(idle) => store.accepts(id, idle),
            None => store.touch(id),
        }
    }
}

struct DispatchJob {
    session_id: Option<String>,
    value: Value,
    cancel: Arc<AtomicBool>,
    reply_tx: mpsc::Sender<DispatchReply>,
}

enum DispatchReply {
    Message(Option<Value>, Option<String>),
    Missing,
    Unavailable(&'static str),
}

// Only a successful initialize opens a session. The dispatch thread assigns the id before
// replying, so that a new session's first tool call always finds the server that initialized it.
fn initialized(shared: &HttpShared, reply: Option<Value>) -> DispatchReply {
    if !reply.as_ref().is_some_and(|r| r.get("result").is_some()) {
        return DispatchReply::Message(reply, None);
    }
    match shared.sessions().create() {
        Some(id) => DispatchReply::Message(reply, Some(id)),
        None => DispatchReply::Unavailable("could not create an MCP session ID"),
    }
}

impl<T: Tools> Server<T> {
    /// Handle a message while its tools can watch `cancel`.
    fn handle_cancellable(&mut self, message: Value, cancel: Arc<AtomicBool>) -> Option<Value> {
        self.tools().set_cancel_flag(Some(cancel));
        let reply = self.handle_value(message);
        self.tools().set_cancel_flag(None);
        reply
    }

    /// Bind a loopback-only TCP listener on `addr` and serve MCP Streamable HTTP until
    /// `config.shutdown` is triggered.
    pub fn serve_http(&mut self, addr: SocketAddr, config: HttpConfig) -> io::Result<()> {
        config.validate()?;
        let listener = bind_loopback(addr)?;
        self.serve_http_listener(listener, config)
    }

    /// Serve MCP Streamable HTTP on an already-bound loopback `listener` until `config.shutdown`
    /// is triggered.
    ///
    /// Concurrent HTTP clients are accepted on bounded worker threads and dispatched onto this
    /// server in strict FIFO order on the calling thread, so multiple clients share one warm
    /// backend without requiring `T: Send` and without corrupting shared state.
    pub fn serve_http_listener(&mut self, listener: TcpListener, config: HttpConfig) -> io::Result<()> {
        serve_listener(listener, config, None, |shared, jobs| {
            for job in jobs {
                if let Some(id) = &job.session_id {
                    self.tools().set_session(id);
                }
                let value = self.handle_cancellable(job.value, job.cancel);
                let reply = match job.session_id {
                    None => {
                        let reply = initialized(shared, value);
                        // Known to the tools before its client reads the id: what another client
                        // does before this one's first call is news to it.
                        if let DispatchReply::Message(_, Some(id)) = &reply {
                            {
                                let store = shared.sessions();
                                self.tools().keep_sessions(&|id| store.sessions.contains_key(id));
                            }
                            self.tools().set_session(id);
                        }
                        reply
                    }
                    id => DispatchReply::Message(value, id),
                };
                let _ = job.reply_tx.send(reply);
            }
        })
    }

    /// Give each initialized HTTP session its own server. The factory, calls and drops all
    /// run on the calling thread, including for tools that cannot be sent between threads.
    /// A full store refuses new sessions instead of discarding another client's work.
    pub fn serve_http_sessions(
        listener: TcpListener,
        config: HttpConfig,
        idle: Duration,
        mut make: impl FnMut() -> io::Result<Self>,
    ) -> io::Result<()> {
        if idle.is_zero() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "session idle timeout must be positive"));
        }
        let limit = config.max_sessions;
        serve_listener(listener, config, Some(idle), |shared, jobs| {
            let mut servers = HashMap::<String, Self>::new();
            loop {
                // A DELETE removes the id immediately. Reap its tools even if no more calls
                // arrive, and before admitting another client into the vacated slot.
                let next = jobs.recv_timeout(idle.min(Duration::from_secs(1)));
                shared.sessions().expire(idle);
                servers.retain(|id, _| shared.sessions().sessions.contains_key(id));
                let job = match next {
                    Ok(job) => job,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                };
                let reply = match job.session_id {
                    Some(id) => match servers.get_mut(&id) {
                        None => DispatchReply::Missing,
                        Some(server) => {
                            let value = server.handle_cancellable(job.value, job.cancel);
                            // Time spent on a long tool call is not idle time.
                            shared.sessions().finish(&id);
                            DispatchReply::Message(value, Some(id))
                        }
                    },
                    None if servers.len() >= limit => DispatchReply::Unavailable("all design sessions are in use"),
                    None => match make() {
                        Err(_) => DispatchReply::Unavailable("could not start a design session"),
                        Ok(mut server) => {
                            let response = initialized(shared, server.handle_value(job.value));
                            if let DispatchReply::Message(_, Some(id)) = &response {
                                servers.insert(id.clone(), server);
                            }
                            response
                        }
                    },
                };
                let _ = job.reply_tx.send(reply);
            }
        })
    }
}

fn serve_listener(
    listener: TcpListener,
    config: HttpConfig,
    design_idle: Option<Duration>,
    dispatch: impl FnOnce(&HttpShared, mpsc::Receiver<DispatchJob>),
) -> io::Result<()> {
    config.validate()?;
    let local_addr = listener.local_addr()?;
    if !local_addr.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing to serve MCP HTTP on non-loopback address {local_addr}: only loopback addresses are permitted"),
        ));
    }
    listener.set_nonblocking(true)?;

    let shared = Arc::new(HttpShared {
        token: config.token,
        max_body: config.max_body,
        max_connections: config.max_connections,
        shutdown: config.shutdown,
        sessions: Mutex::new(SessionStore::new(config.max_sessions, config.session_id_generator)),
        design_idle,
        open_connections: AtomicUsize::new(0),
        active_streams: ActiveStreams::default(),
        flights: Mutex::default(),
        #[cfg(test)]
        refuse_threads: config.refuse_threads,
        #[cfg(test)]
        accept_errors: config.accept_errors,
        #[cfg(test)]
        accept_error_delay: config.accept_error_delay,
    });
    let (work_tx, work_rx) = mpsc::channel::<DispatchJob>();

    std::thread::scope(|scope| {
        let accept_shared = Arc::clone(&shared);
        let accept_tx = work_tx;
        // With no thread to accept on there is nothing to serve: an error, not a panic (#26214).
        let accept = start_thread(&shared, "mcp http accept", scope, move || accept_loop(listener, scope, &accept_shared, accept_tx))?;

        // Admitted tool calls drain on this thread before reporting a listener error.
        dispatch(&shared, work_rx);
        accept.join().map_err(|_| io::Error::other("MCP HTTP accept thread ended unexpectedly"))?
    })
}

/// Start `work` on a thread of `scope`. An error when the operating system gives no thread (its
/// thread limit is reached), where `Scope::spawn` would panic and end the server (#26214).
fn start_thread<'scope, T: Send + 'scope>(
    shared: &HttpShared,
    name: &str,
    scope: &'scope std::thread::Scope<'scope, '_>,
    work: impl FnOnce() -> T + Send + 'scope,
) -> io::Result<std::thread::ScopedJoinHandle<'scope, T>> {
    #[cfg(test)]
    if shared.refuse_threads.load(Ordering::SeqCst) {
        return Err(io::Error::new(io::ErrorKind::WouldBlock, "failed to spawn thread"));
    }
    #[cfg(not(test))]
    let _ = shared;
    std::thread::Builder::new().name(name.into()).spawn_scoped(scope, work)
}

/// A stalled stderr reader must never delay listener recovery. One bounded, best-effort
/// process-wide diagnostic queue also avoids creating a thread for every error or listener.
fn report_accept_retry(error: &io::Error) {
    static DIAGNOSTICS: OnceLock<Option<mpsc::SyncSender<String>>> = OnceLock::new();
    if let Some(sender) = DIAGNOSTICS.get_or_init(|| {
        let (sender, messages) = mpsc::sync_channel::<String>(1);
        std::thread::Builder::new()
            .name("mcp http diagnostic".into())
            .spawn(move || {
                for message in messages {
                    let _ = writeln!(io::stderr().lock(), "{message}");
                }
            })
            .map(drop)
            .ok()?;
        Some(sender)
    }) {
        let _ = sender.try_send(format!("MCP HTTP accept failed; retrying: {error}"));
    }
}

/// A full descriptor table can make a healthy listener temporarily refuse connections.
/// Retry with a delay, and reset the error count when the listener becomes responsive again.
fn accept_with_retry(
    mut accept: impl FnMut() -> io::Result<(TcpStream, SocketAddr)>,
    shutdown: &AtomicBool,
    mut pause: impl FnMut(Duration),
) -> io::Result<Option<TcpStream>> {
    let mut errors = 0;
    while !shutdown.load(Ordering::SeqCst) {
        match accept() {
            Ok((stream, _)) => return Ok(Some(stream)),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                errors = 0;
                pause(ACCEPT_POLL);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                if errors == 0 {
                    report_accept_retry(&e);
                }
                errors += 1;
                if errors == MAX_ACCEPT_ERRORS {
                    return Err(io::Error::new(e.kind(), format!("MCP HTTP accept failed {errors} times in a row: {e}")));
                }
                pause(ACCEPT_ERROR_DELAY);
            }
        }
    }
    Ok(None)
}

fn accept_loop<'scope>(
    listener: TcpListener,
    scope: &'scope std::thread::Scope<'scope, '_>,
    shared: &Arc<HttpShared>,
    work_tx: mpsc::Sender<DispatchJob>,
) -> io::Result<()> {
    let result = loop {
        let accept = || {
            #[cfg(test)]
            if shared.accept_errors.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok() {
                return Err(io::Error::other("injected accept failure"));
            }
            listener.accept()
        };
        let pause = |delay| {
            #[cfg(test)]
            if delay == ACCEPT_ERROR_DELAY {
                std::thread::sleep(shared.accept_error_delay);
                return;
            }
            std::thread::sleep(delay);
        };
        let stream = match accept_with_retry(accept, &shared.shutdown, pause) {
            Ok(Some(stream)) => stream,
            Ok(None) => break Ok(()),
            Err(e) => break Err(e),
        };
        if shared.shutdown.load(Ordering::SeqCst) {
            drop(stream);
            break Ok(());
        }
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_nodelay(true);

        if shared.open_connections.fetch_add(1, Ordering::Relaxed) >= shared.max_connections {
            shared.open_connections.fetch_sub(1, Ordering::Relaxed);
            let mut stream = stream;
            let _ = write_json_response(&mut stream, 503, "Service Unavailable", None, &json!({"error": "too many concurrent connections"}), false);
            let _ = stream.shutdown(Shutdown::Both);
            continue;
        }

        let stream_id = match shared.active_streams.insert(&stream) {
            Ok(id) => id,
            Err(_) => {
                // Without a file handle to track it, stopping the listener could leave this
                // connection blocked. Refuse it and give its seat back.
                shared.open_connections.fetch_sub(1, Ordering::Relaxed);
                let mut stream = stream;
                let _ = write_json_response(
                    &mut stream,
                    503,
                    "Service Unavailable",
                    None,
                    &json!({"error": "no file handle to track this connection"}),
                    false,
                );
                let _ = stream.shutdown(Shutdown::Both);
                continue;
            }
        };
        if shared.shutdown.load(Ordering::SeqCst) {
            shared.open_connections.fetch_sub(1, Ordering::Relaxed);
            shared.active_streams.remove(stream_id);
            let _ = stream.shutdown(Shutdown::Both);
            break Ok(());
        }

        let conn_shared = Arc::clone(shared);
        let conn_tx = work_tx.clone();
        // The stream moves into its thread; a copy stays here to answer on if there is none.
        let reply_on = stream.try_clone().ok();
        let started = start_thread(shared, "mcp http connection", scope, move || {
            let _guard = ConnectionGuard { shared: &conn_shared, stream_id };
            handle_connection(stream, &conn_shared, &conn_tx);
        });
        if started.is_err() {
            // No thread for it: its seat goes back, and the client reads why instead of the
            // server ending (#26214).
            shared.open_connections.fetch_sub(1, Ordering::Relaxed);
            shared.active_streams.remove(stream_id);
            if let Some(mut stream) = reply_on {
                let _ = write_json_response(
                    &mut stream,
                    503,
                    "Service Unavailable",
                    None,
                    &json!({"error": "no thread to serve this connection"}),
                    false,
                );
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    };
    // The shutdown flag belongs to the caller and may also serve healthy listeners.
    drop(listener);
    shared.active_streams.close_all();
    drop(work_tx);
    result
}

struct TimedStream {
    socket: TcpStream,
    shutdown: Arc<AtomicBool>,
    deadline: Option<Instant>,
    reading_request: bool,
}

impl TimedStream {
    fn new(socket: TcpStream, shutdown: Arc<AtomicBool>) -> Self {
        Self { socket, shutdown, deadline: None, reading_request: false }
    }

    fn begin_idle(&mut self) {
        self.reading_request = false;
        self.deadline = Some(Instant::now() + IDLE_TIMEOUT);
    }

    fn begin_request(&mut self) {
        self.reading_request = true;
        self.deadline = Some(Instant::now() + REQUEST_TIMEOUT);
    }
}

impl Read for TimedStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.shutdown.load(Ordering::SeqCst) {
                return if self.reading_request { Err(io::Error::new(io::ErrorKind::ConnectionAborted, "server shutting down")) } else { Ok(0) };
            }
            let wait = match self.deadline {
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "request timed out"));
                    }
                    left.min(STOP_POLL)
                }
                None => STOP_POLL,
            };
            self.socket.set_read_timeout(Some(wait))?;
            match self.socket.read(buf) {
                Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => continue,
                other => return other,
            }
        }
    }
}

struct RequestHead {
    method: String,
    path: String,
    http_1_1: bool,
    headers: Vec<(String, String)>,
}

impl RequestHead {
    fn header_values<'a, 'b>(&'a self, name: &'b str) -> impl Iterator<Item = &'a str> + use<'a, 'b> {
        self.headers.iter().filter(move |(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn single_header(&self, name: &str) -> Result<Option<&str>, ()> {
        let mut iter = self.header_values(name);
        let Some(first) = iter.next() else {
            return Ok(None);
        };
        if iter.next().is_some() {
            return Err(());
        }
        Ok(Some(first))
    }

    fn wants_keep_alive(&self) -> bool {
        let mut has_close = false;
        let mut has_keep_alive = false;
        for val in self.header_values("connection") {
            for token in val.split(',').map(str::trim) {
                if token.eq_ignore_ascii_case("close") {
                    has_close = true;
                } else if token.eq_ignore_ascii_case("keep-alive") {
                    has_keep_alive = true;
                }
            }
        }
        if self.http_1_1 { !has_close } else { has_keep_alive && !has_close }
    }
}

enum HeadError {
    Eof,
    BadRequest(&'static str),
    HeadersTooLarge,
    UnsupportedVersion,
    Io,
}

enum BodyError {
    BadRequest(&'static str),
    PayloadTooLarge,
    UnsupportedTransferEncoding,
    Io,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResponseFormat {
    Json,
    Sse,
}

fn read_line_bounded(reader: &mut impl BufRead, max_len: usize) -> Result<Option<Vec<u8>>, HeadError> {
    let mut line = Vec::new();
    let mut received = false;
    loop {
        let chunk = match reader.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Err(if received { HeadError::Io } else { HeadError::Eof }),
            Err(_) => return Err(HeadError::Io),
        };
        if chunk.is_empty() {
            return if received { Err(HeadError::Io) } else { Ok(None) };
        }
        received = true;
        let (found, used) = match chunk.iter().position(|&b| b == b'\n') {
            Some(pos) => (true, pos + 1),
            None => (false, chunk.len()),
        };
        if line.len().saturating_add(used) > max_len {
            reader.consume(used);
            return Err(HeadError::HeadersTooLarge);
        }
        line.extend_from_slice(&chunk[..used]);
        reader.consume(used);
        if found {
            break;
        }
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(line))
}

fn read_request_head(reader: &mut BufReader<TimedStream>) -> Result<RequestHead, HeadError> {
    reader.get_mut().begin_idle();
    let Some(first_line) = read_line_bounded(reader, MAX_HEADER_LINE)? else {
        return Err(HeadError::Eof);
    };
    reader.get_mut().begin_request();
    let mut total_bytes = first_line.len();
    let request_line = std::str::from_utf8(&first_line).map_err(|_| HeadError::BadRequest("invalid UTF-8 in request line"))?;
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(HeadError::BadRequest("malformed HTTP request line"));
    };
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(HeadError::BadRequest("invalid HTTP method"));
    }
    let http_1_1 = match version {
        "HTTP/1.1" => true,
        "HTTP/1.0" => false,
        _ => return Err(HeadError::UnsupportedVersion),
    };
    if !target.starts_with('/') {
        return Err(HeadError::BadRequest("request target must be origin-form"));
    }
    let path = target.split_once('?').map_or(target, |(p, _)| p).to_string();

    let mut headers = Vec::new();
    loop {
        let Some(raw) = read_line_bounded(reader, MAX_HEADER_LINE)? else {
            return Err(HeadError::BadRequest("unexpected EOF in HTTP headers"));
        };
        if raw.is_empty() {
            break;
        }
        total_bytes = total_bytes.saturating_add(raw.len());
        if total_bytes > MAX_HEADER_BYTES || headers.len() >= MAX_HEADERS {
            return Err(HeadError::HeadersTooLarge);
        }
        let line = std::str::from_utf8(&raw).map_err(|_| HeadError::BadRequest("invalid UTF-8 in HTTP header"))?;
        if line.starts_with([' ', '\t']) {
            return Err(HeadError::BadRequest("obsolete header folding is not allowed"));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(HeadError::BadRequest("malformed HTTP header"));
        };
        if name.is_empty() || !name.bytes().all(is_header_token_byte) {
            return Err(HeadError::BadRequest("invalid HTTP header name"));
        }
        let value = value.trim_matches([' ', '\t']).to_string();
        headers.push((name.to_ascii_lowercase(), value));
    }

    Ok(RequestHead { method: method.to_string(), path, http_1_1, headers })
}

fn is_header_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~')
}

enum BodyKind {
    Empty,
    Length(usize),
    Chunked,
}

fn classify_body(head: &RequestHead, max_body: usize) -> Result<BodyKind, BodyError> {
    let te_values: Vec<&str> = head.header_values("transfer-encoding").collect();
    let cl_values: Vec<&str> = head.header_values("content-length").collect();
    if !te_values.is_empty() && !cl_values.is_empty() {
        return Err(BodyError::BadRequest("both Transfer-Encoding and Content-Length present"));
    }
    match te_values.as_slice() {
        [] => {}
        [single] if single.trim().eq_ignore_ascii_case("chunked") => return Ok(BodyKind::Chunked),
        _ => return Err(BodyError::UnsupportedTransferEncoding),
    }
    match cl_values.as_slice() {
        [] => Ok(BodyKind::Empty),
        [raw] => {
            if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                return Err(BodyError::BadRequest("invalid Content-Length"));
            }
            let len = raw.parse::<usize>().map_err(|_| BodyError::PayloadTooLarge)?;
            if len > max_body {
                return Err(BodyError::PayloadTooLarge);
            }
            Ok(BodyKind::Length(len))
        }
        _ => Err(BodyError::BadRequest("duplicate Content-Length header")),
    }
}

fn read_body(reader: &mut BufReader<TimedStream>, kind: BodyKind, max_body: usize) -> Result<Vec<u8>, BodyError> {
    match kind {
        BodyKind::Empty => Ok(Vec::new()),
        BodyKind::Length(len) => {
            let mut body = Vec::with_capacity(len.min(64 * 1024));
            let mut limited = reader.by_ref().take(len as u64);
            limited.read_to_end(&mut body).map_err(|_| BodyError::Io)?;
            if body.len() != len {
                return Err(BodyError::Io);
            }
            Ok(body)
        }
        BodyKind::Chunked => read_chunked_body(reader, max_body),
    }
}

fn read_chunked_body(reader: &mut BufReader<TimedStream>, max_body: usize) -> Result<Vec<u8>, BodyError> {
    let mut body = Vec::new();
    for _ in 0..MAX_CHUNKS {
        let line = match read_line_bounded(reader, MAX_CHUNK_LINE) {
            Ok(Some(l)) => l,
            Ok(None) | Err(HeadError::Io | HeadError::Eof) => return Err(BodyError::Io),
            Err(_) => return Err(BodyError::BadRequest("invalid chunk size line")),
        };
        let line = std::str::from_utf8(&line).map_err(|_| BodyError::BadRequest("non-UTF-8 chunk size"))?;
        let size_hex = line.split_once(';').map_or(line, |(s, _)| s).trim();
        if size_hex.is_empty() || !size_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(BodyError::BadRequest("invalid chunk size"));
        }
        let chunk_size = usize::from_str_radix(size_hex, 16).map_err(|_| BodyError::PayloadTooLarge)?;
        if chunk_size == 0 {
            for _ in 0..MAX_TRAILER_LINES {
                let trailer = match read_line_bounded(reader, MAX_HEADER_LINE) {
                    Ok(Some(l)) => l,
                    Ok(None) | Err(HeadError::Io | HeadError::Eof) => return Err(BodyError::Io),
                    Err(_) => return Err(BodyError::BadRequest("invalid chunk trailer")),
                };
                if trailer.is_empty() {
                    return Ok(body);
                }
            }
            return Err(BodyError::BadRequest("too many chunk trailers"));
        }
        if body.len().saturating_add(chunk_size) > max_body {
            return Err(BodyError::PayloadTooLarge);
        }
        let start = body.len();
        body.reserve(chunk_size.min(64 * 1024));
        let mut limited = reader.by_ref().take(chunk_size as u64);
        limited.read_to_end(&mut body).map_err(|_| BodyError::Io)?;
        if body.len().saturating_sub(start) != chunk_size {
            return Err(BodyError::Io);
        }
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).map_err(|_| BodyError::Io)?;
        if crlf != *b"\r\n" {
            return Err(BodyError::BadRequest("chunk missing trailing CRLF"));
        }
    }
    Err(BodyError::PayloadTooLarge)
}

fn check_bearer_auth(head: &RequestHead, expected_token: &str) -> bool {
    let Ok(Some(value)) = head.single_header("authorization") else {
        return false;
    };
    let Some((scheme, rest)) = value.split_once([' ', '\t']) else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return false;
    }
    let token = rest.trim_matches([' ', '\t']);
    !token.is_empty() && tokens_match(token, expected_token)
}

fn is_json_content_type(value: &str) -> bool {
    value.split(';').next().is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

fn accept_range(current: &mut Option<(u8, bool)>, specificity: u8, accepted: bool) {
    match *current {
        Some((previous, _)) if previous > specificity => {}
        Some((previous, was_accepted)) if previous == specificity => *current = Some((specificity, was_accepted || accepted)),
        _ => *current = Some((specificity, accepted)),
    }
}

fn negotiate_post_format(accept: Option<&str>) -> Option<ResponseFormat> {
    let Some(raw) = accept.map(str::trim).filter(|s| !s.is_empty()) else {
        return Some(ResponseFormat::Json);
    };
    let mut accepts_json = None;
    let mut accepts_sse = None;
    for part in raw.split(',') {
        let mut segments = part.split(';');
        let Some(range) = segments.next().map(str::trim) else {
            continue;
        };
        let zero_q = segments.any(|param| {
            param.split_once('=').is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case("q") && v.trim().parse::<f32>().is_ok_and(|q| q <= 0.0))
        });
        // RFC 9110 section 12.5.1: the most specific matching range sets a type's
        // quality. Keep exclusions too, so a wildcard cannot undo an explicit q=0.
        if range == "*/*" {
            accept_range(&mut accepts_json, 0, !zero_q);
            accept_range(&mut accepts_sse, 0, !zero_q);
        } else if range.eq_ignore_ascii_case("application/*") {
            accept_range(&mut accepts_json, 1, !zero_q);
        } else if range.eq_ignore_ascii_case("text/*") {
            accept_range(&mut accepts_sse, 1, !zero_q);
        } else if range.eq_ignore_ascii_case("application/json") {
            accept_range(&mut accepts_json, 2, !zero_q);
        } else if range.eq_ignore_ascii_case("text/event-stream") {
            accept_range(&mut accepts_sse, 2, !zero_q);
        }
    }
    if accepts_json.is_some_and(|(_, accepted)| accepted) {
        Some(ResponseFormat::Json)
    } else if accepts_sse.is_some_and(|(_, accepted)| accepted) {
        Some(ResponseFormat::Sse)
    } else {
        None
    }
}

fn is_initialize_request(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.get("method").and_then(Value::as_str) == Some("initialize") && o.get("id").is_some_and(|id| !id.is_null()))
}

fn handle_connection(stream: TcpStream, shared: &HttpShared, work_tx: &mpsc::Sender<DispatchJob>) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(TimedStream::new(stream, Arc::clone(&shared.shutdown)));

    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        let head = match read_request_head(&mut reader) {
            Ok(head) => head,
            Err(HeadError::Eof | HeadError::Io) => break,
            Err(HeadError::BadRequest(msg)) => {
                let _ = write_json_response(&mut writer, 400, "Bad Request", None, &json!({"error": msg}), false);
                break;
            }
            Err(HeadError::HeadersTooLarge) => {
                let _ = write_json_response(&mut writer, 431, "Request Header Fields Too Large", None, &json!({"error": "headers too large"}), false);
                break;
            }
            Err(HeadError::UnsupportedVersion) => {
                let _ = write_json_response(&mut writer, 505, "HTTP Version Not Supported", None, &json!({"error": "HTTP/1.1 required"}), false);
                break;
            }
        };

        // 1. DNS rebinding protection: Host header must be loopback (and present in HTTP/1.1).
        match head.single_header("host") {
            Ok(Some(host)) if is_loopback_host_port(host) => {}
            Ok(None) if !head.http_1_1 => {}
            Ok(None) => {
                let _ = write_json_response(&mut writer, 400, "Bad Request", None, &json!({"error": "missing Host header"}), false);
                break;
            }
            _ => {
                let _ = write_json_response(&mut writer, 403, "Forbidden", None, &json!({"error": "forbidden Host header"}), false);
                break;
            }
        }

        // 2. DNS rebinding protection: Origin header, if present, must be loopback.
        match head.single_header("origin") {
            Ok(None) => {}
            Ok(Some(origin)) if is_loopback_origin(origin) => {}
            _ => {
                let _ = write_json_response(&mut writer, 403, "Forbidden", None, &json!({"error": "forbidden Origin header"}), false);
                break;
            }
        }

        // 3. Mandatory Bearer token authentication (constant-time).
        if !check_bearer_auth(&head, &shared.token) {
            let _ = write_unauthorized(&mut writer);
            break;
        }

        // 4. Endpoint path check.
        if head.path != MCP_PATH {
            let _ = write_json_response(&mut writer, 404, "Not Found", None, &json!({"error": "not found"}), false);
            break;
        }

        let keep_alive = head.wants_keep_alive() && !shared.shutdown.load(Ordering::SeqCst);

        // GET and DELETE do not use their request body, but its framing still determines
        // where the next request on this connection starts.
        if matches!(head.method.as_str(), "GET" | "DELETE") && read_request_body(&head, &mut reader, &mut writer, shared.max_body).is_none() {
            break;
        }

        match head.method.as_str() {
            "GET" => {
                // Validate session ID if one was sent; otherwise return 405 per MCP Streamable
                // HTTP spec (this server does not push unsolicited server-initiated SSE events).
                match head.single_header("mcp-session-id") {
                    Ok(None) => {}
                    Ok(Some(sid)) => {
                        if !shared.accepts_session(sid) {
                            let _ = write_json_response(&mut writer, 404, "Not Found", None, &json!({"error": "session not found"}), keep_alive);
                            if !keep_alive {
                                break;
                            }
                            continue;
                        }
                    }
                    Err(()) => {
                        let _ =
                            write_json_response(&mut writer, 400, "Bad Request", None, &json!({"error": "duplicate Mcp-Session-Id header"}), false);
                        break;
                    }
                }
                if write_method_not_allowed(&mut writer, "POST, DELETE", keep_alive).is_err() || !keep_alive {
                    break;
                }
            }
            "DELETE" => {
                let sid = match head.single_header("mcp-session-id") {
                    Ok(Some(sid)) if !sid.is_empty() => sid,
                    Ok(_) => {
                        let _ = write_json_response(&mut writer, 400, "Bad Request", None, &json!({"error": "missing Mcp-Session-Id header"}), false);
                        break;
                    }
                    Err(()) => {
                        let _ =
                            write_json_response(&mut writer, 400, "Bad Request", None, &json!({"error": "duplicate Mcp-Session-Id header"}), false);
                        break;
                    }
                };
                let removed = shared.sessions().remove(sid);
                let sent = if removed {
                    write_no_content(&mut writer, keep_alive)
                } else {
                    write_json_response(&mut writer, 404, "Not Found", None, &json!({"error": "session not found"}), keep_alive)
                };
                if sent.is_err() || !keep_alive {
                    break;
                }
            }
            "POST" => {
                if !handle_post(&head, &mut reader, &mut writer, shared, work_tx, keep_alive) || !keep_alive {
                    break;
                }
            }
            _ => {
                let _ = write_method_not_allowed(&mut writer, "POST, DELETE", false);
                break;
            }
        }
    }
}

/// Read a framed request body, sending an error and requiring the connection to close if invalid.
fn read_request_body(head: &RequestHead, reader: &mut BufReader<TimedStream>, writer: &mut TcpStream, max_body: usize) -> Option<Vec<u8>> {
    let body_kind = match classify_body(head, max_body) {
        Ok(kind) => kind,
        Err(BodyError::BadRequest(msg)) => {
            let _ = write_json_response(writer, 400, "Bad Request", None, &json!({"error": msg}), false);
            return None;
        }
        Err(BodyError::PayloadTooLarge) => {
            let _ = write_json_response(writer, 413, "Payload Too Large", None, &json!({"error": "request body too large"}), false);
            return None;
        }
        Err(BodyError::UnsupportedTransferEncoding) => {
            let _ = write_json_response(writer, 501, "Not Implemented", None, &json!({"error": "unsupported Transfer-Encoding"}), false);
            return None;
        }
        Err(BodyError::Io) => return None,
    };

    if head.header_values("expect").any(|v| v.eq_ignore_ascii_case("100-continue"))
        && (writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").is_err() || writer.flush().is_err())
    {
        return None;
    }

    match read_body(reader, body_kind, max_body) {
        Ok(body) => Some(body),
        Err(BodyError::BadRequest(msg)) => {
            let _ = write_json_response(writer, 400, "Bad Request", None, &json!({"error": msg}), false);
            None
        }
        Err(BodyError::PayloadTooLarge) => {
            let _ = write_json_response(writer, 413, "Payload Too Large", None, &json!({"error": "request body too large"}), false);
            None
        }
        Err(BodyError::UnsupportedTransferEncoding) => {
            let _ = write_json_response(writer, 501, "Not Implemented", None, &json!({"error": "unsupported Transfer-Encoding"}), false);
            None
        }
        Err(BodyError::Io) => None,
    }
}

/// Handle one `POST /mcp` request. Returns `true` if the connection stream remains clean and may
/// be reused for HTTP keep-alive.
fn handle_post(
    head: &RequestHead,
    reader: &mut BufReader<TimedStream>,
    writer: &mut TcpStream,
    shared: &HttpShared,
    work_tx: &mpsc::Sender<DispatchJob>,
    keep_alive: bool,
) -> bool {
    if let Ok(Some(ct)) = head.single_header("content-type")
        && !is_json_content_type(ct)
    {
        let _ = write_json_response(writer, 415, "Unsupported Media Type", None, &json!({"error": "Content-Type must be application/json"}), false);
        return false;
    }

    let Some(format) = negotiate_post_format(head.single_header("accept").ok().flatten()) else {
        let _ = write_json_response(writer, 406, "Not Acceptable", None, &json!({"error": "Accept must allow application/json"}), false);
        return false;
    };

    let req_session_id = match head.single_header("mcp-session-id") {
        Ok(sid) => sid.map(str::to_owned),
        Err(()) => {
            let _ = write_json_response(writer, 400, "Bad Request", None, &json!({"error": "duplicate Mcp-Session-Id header"}), false);
            return false;
        }
    };

    if let Some(sid) = req_session_id.as_deref()
        && !shared.accepts_session(sid)
    {
        let _ = write_json_response(writer, 404, "Not Found", None, &json!({"error": "session not found"}), false);
        return false;
    }

    let Some(body) = read_request_body(head, reader, writer, shared.max_body) else {
        return false;
    };

    let text = match std::str::from_utf8(&body) {
        Ok(t) => t,
        Err(_) => {
            let err = rpc_error(Value::Null, PARSE_ERROR, "parse error: input is not UTF-8");
            return write_json_response(writer, 400, "Bad Request", req_session_id.as_deref(), &err, keep_alive).is_ok();
        }
    };
    let parsed: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            let err = rpc_error(Value::Null, PARSE_ERROR, format!("parse error: {e}"));
            return write_json_response(writer, 400, "Bad Request", req_session_id.as_deref(), &err, keep_alive).is_ok();
        }
    };

    let initializing = is_initialize_request(&parsed);
    if initializing {
        if req_session_id.is_some() {
            return write_json_response(
                writer,
                400,
                "Bad Request",
                None,
                &json!({"error": "initialize must not include Mcp-Session-Id"}),
                keep_alive,
            )
            .is_ok();
        }
    } else if req_session_id.is_none() {
        return write_json_response(writer, 400, "Bad Request", None, &json!({"error": "missing Mcp-Session-Id header"}), keep_alive).is_ok();
    }

    // Recheck after reading the body, and keep the design alive from admission until
    // dispatch finishes. A slow call from another client can occupy the queue for hours.
    if let (Some(id), Some(idle)) = (req_session_id.as_deref(), shared.design_idle)
        && !shared.sessions().reserve(id, idle)
    {
        return write_json_response(writer, 404, "Not Found", None, &json!({"error": "session not found"}), keep_alive).is_ok();
    }
    let (reply_tx, reply_rx) = mpsc::channel();
    let flight = shared.admit(req_session_id.as_deref(), &parsed);
    let cancel = Arc::clone(&flight.cancel);
    if let Err(failed) = work_tx.send(DispatchJob { session_id: req_session_id, value: parsed, cancel, reply_tx }) {
        if shared.design_idle.is_some()
            && let Some(id) = failed.0.session_id
        {
            shared.sessions().finish(&id);
        }
        let _ = write_json_response(writer, 503, "Service Unavailable", None, &json!({"error": "server shutting down"}), false);
        return false;
    }
    let Ok(reply) = reply_rx.recv() else {
        let _ = write_json_response(writer, 503, "Service Unavailable", None, &json!({"error": "server shutting down"}), false);
        return false;
    };

    let (reply, response_session_id) = match reply {
        DispatchReply::Message(value, id) => (value, id),
        DispatchReply::Missing => {
            return write_json_response(writer, 404, "Not Found", None, &json!({"error": "session not found"}), keep_alive).is_ok();
        }
        DispatchReply::Unavailable(reason) => {
            return write_json_response(writer, 503, "Service Unavailable", None, &json!({"error": reason}), keep_alive).is_ok();
        }
    };

    match reply {
        Some(reply_value) => match format {
            ResponseFormat::Json => write_json_response(writer, 200, "OK", response_session_id.as_deref(), &reply_value, keep_alive).is_ok(),
            ResponseFormat::Sse => write_sse_response(writer, response_session_id.as_deref(), &reply_value, keep_alive).is_ok(),
        },
        None => write_accepted(writer, response_session_id.as_deref(), keep_alive).is_ok(),
    }
}

fn connection_header(keep_alive: bool) -> &'static str {
    if keep_alive { "keep-alive" } else { "close" }
}

fn write_json_response(
    writer: &mut TcpStream,
    status: u16,
    reason: &str,
    session_id: Option<&str>,
    body: &Value,
    keep_alive: bool,
) -> io::Result<()> {
    let payload = serde_json::to_vec(body).map_err(io::Error::other)?;
    let mut buf = Vec::with_capacity(256 + payload.len());
    let _ = write!(
        buf,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: {}\r\n",
        payload.len(),
        connection_header(keep_alive),
    );
    if let Some(sid) = session_id {
        let _ = write!(buf, "Mcp-Session-Id: {sid}\r\n");
    }
    buf.extend_from_slice(b"\r\n");
    buf.extend_from_slice(&payload);
    writer.write_all(&buf)?;
    writer.flush()
}

fn write_sse_response(writer: &mut TcpStream, session_id: Option<&str>, body: &Value, keep_alive: bool) -> io::Result<()> {
    let json_text = body.to_string();
    let payload = format!("event: message\ndata: {json_text}\n\n");
    let mut buf = Vec::with_capacity(256 + payload.len());
    let _ = write!(
        buf,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: {}\r\n",
        payload.len(),
        connection_header(keep_alive),
    );
    if let Some(sid) = session_id {
        let _ = write!(buf, "Mcp-Session-Id: {sid}\r\n");
    }
    buf.extend_from_slice(b"\r\n");
    buf.extend_from_slice(payload.as_bytes());
    writer.write_all(&buf)?;
    writer.flush()
}

fn write_accepted(writer: &mut TcpStream, session_id: Option<&str>, keep_alive: bool) -> io::Result<()> {
    let mut buf = Vec::with_capacity(256);
    let _ =
        write!(buf, "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nCache-Control: no-store\r\nConnection: {}\r\n", connection_header(keep_alive),);
    if let Some(sid) = session_id {
        let _ = write!(buf, "Mcp-Session-Id: {sid}\r\n");
    }
    buf.extend_from_slice(b"\r\n");
    writer.write_all(&buf)?;
    writer.flush()
}

fn write_no_content(writer: &mut TcpStream, keep_alive: bool) -> io::Result<()> {
    let response = format!("HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nConnection: {}\r\n\r\n", connection_header(keep_alive));
    writer.write_all(response.as_bytes())?;
    writer.flush()
}

fn write_unauthorized(writer: &mut TcpStream) -> io::Result<()> {
    let payload = br#"{"error":"unauthorized"}"#;
    let mut buf = Vec::with_capacity(256 + payload.len());
    let _ = write!(
        buf,
        "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer realm=\"solidcraft-mcp\"\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        payload.len(),
    );
    buf.extend_from_slice(payload);
    writer.write_all(&buf)?;
    writer.flush()
}

fn write_method_not_allowed(writer: &mut TcpStream, allow: &str, keep_alive: bool) -> io::Result<()> {
    let payload = br#"{"error":"method not allowed"}"#;
    let mut buf = Vec::with_capacity(256 + payload.len());
    let _ = write!(
        buf,
        "HTTP/1.1 405 Method Not Allowed\r\nAllow: {allow}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: {}\r\n\r\n",
        payload.len(),
        connection_header(keep_alive),
    );
    buf.extend_from_slice(payload);
    writer.write_all(&buf)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Effect, Info, object, string, text_result, tool};

    #[derive(Default)]
    struct Counter {
        count: usize,
        items: Vec<String>,
        _lifetime: Option<mpsc::Sender<()>>,
    }

    impl Tools for Counter {
        fn instructions(&self) -> String {
            "Counter test tools.".into()
        }
        fn list(&mut self) -> Vec<Value> {
            vec![
                tool("add", "Add", "Add an item.", object(json!({"item": string("Item")}), &["item"]), Effect::Edits),
                tool("count", "Count", "Count items.", object(json!({}), &[]), Effect::ReadOnly),
            ]
        }
        fn call(&mut self, name: &str, args: &Value) -> Value {
            match name {
                "add" => {
                    let item = args["item"].as_str().unwrap_or_default().to_string();
                    self.count += 1;
                    self.items.push(item);
                    text_result(json!({"count": self.count}).to_string(), false)
                }
                "count" => text_result(json!({"count": self.count, "items": self.items}).to_string(), false),
                _ => text_result("unknown tool", true),
            }
        }
    }

    struct RawResponse {
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
    }

    impl RawResponse {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
        }

        fn json(&self) -> Value {
            serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("not JSON ({e}): {:?}", self.body))
        }
    }

    fn send_raw(addr: SocketAddr, request: &[u8]) -> RawResponse {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream.write_all(request).unwrap();
        stream.flush().unwrap();

        read_raw_response(&mut BufReader::new(stream))
    }

    fn read_raw_response(reader: &mut impl BufRead) -> RawResponse {
        let mut status_line = String::new();
        reader.read_line(&mut status_line).unwrap();
        let status = status_line.split_whitespace().nth(1).unwrap().parse::<u16>().unwrap();
        let mut headers = Vec::new();
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                break;
            }
            let (k, v) = trimmed.split_once(':').unwrap();
            let v = v.trim().to_string();
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.parse().unwrap();
            }
            headers.push((k.to_ascii_lowercase(), v));
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 {
            reader.read_exact(&mut body).unwrap();
        }
        RawResponse { status, headers, body: String::from_utf8(body).unwrap() }
    }

    fn post_json(addr: SocketAddr, token: Option<&str>, session_id: Option<&str>, body: &Value) -> RawResponse {
        let payload = body.to_string();
        let mut req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n",
            payload.len()
        );
        if let Some(t) = token {
            req.push_str(&format!("Authorization: Bearer {t}\r\n"));
        }
        if let Some(sid) = session_id {
            req.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
        }
        req.push_str("\r\n");
        req.push_str(&payload);
        send_raw(addr, req.as_bytes())
    }

    fn start_test_server(token: &str) -> (SocketAddr, HttpStop, std::thread::JoinHandle<io::Result<()>>) {
        start_test_server_with_config(HttpConfig::new(token))
    }

    fn start_test_server_with_config(config: HttpConfig) -> (SocketAddr, HttpStop, std::thread::JoinHandle<io::Result<()>>) {
        let listener = bind_loopback(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = HttpStop::new(addr, Arc::clone(&config.shutdown));
        let handle = std::thread::spawn(move || {
            let info = Info { name: "counter", title: "Counter", version: "1.0.0", max_line: 1 << 16 };
            let mut server = Server::new(info, Counter::default());
            server.serve_http_listener(listener, config)
        });
        (addr, stop, handle)
    }

    #[test]
    fn accept_exclusions_override_less_specific_wildcards() {
        for (accept, expected) in [
            ("application/json;q=0, */*;q=1", Some(ResponseFormat::Sse)),
            ("*/*;q=1, application/json;q=0", Some(ResponseFormat::Sse)),
            ("application/*;q=0, */*;q=1", Some(ResponseFormat::Sse)),
            ("application/json;q=0, application/*;q=1", None),
            ("application/json;q=0, text/event-stream;q=0, */*;q=1", None),
            ("*/*;q=1, application/*;q=0, text/*;q=0", None),
            ("application/*;q=0, application/json;q=1", Some(ResponseFormat::Json)),
            ("application/json;q=1, application/*;q=0", Some(ResponseFormat::Json)),
            ("*/*;q=0, text/*;q=1, text/event-stream;q=0", None),
            ("*/*;q=0, text/*;q=0, text/event-stream;q=1", Some(ResponseFormat::Sse)),
        ] {
            assert!(negotiate_post_format(Some(accept)) == expected, "{accept}");
        }
    }

    #[test]
    fn post_does_not_send_an_explicitly_excluded_response_type() {
        let token = "accept-token-0123456789abcdef";
        let (addr, stop, handle) = start_test_server(token);
        let payload = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}).to_string();
        let request = |accept: &str| {
            format!(
                "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: {accept}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            )
        };
        let sse = send_raw(addr, request("application/json;q=0, */*;q=1").as_bytes());
        let refused = send_raw(addr, request("application/json;q=0, text/event-stream;q=0, */*;q=1").as_bytes());
        stop.stop();
        handle.join().unwrap().unwrap();

        assert_eq!(sse.status, 200);
        assert_eq!(sse.header("content-type"), Some("text/event-stream"));
        assert!(sse.body.starts_with("event: message\ndata: "));
        assert_eq!(refused.status, 406);
    }

    #[test]
    fn non_loopback_addresses_are_rejected() {
        for bad in ["0.0.0.0:8765", "[::]:8765", "192.168.1.10:8765", "10.0.0.1:8765", "example.com:8765", "not-an-addr"] {
            assert!(parse_loopback_addr(bad).is_err(), "{bad} should be rejected");
        }
        for good in ["127.0.0.1:8765", "127.0.0.1:0", "[::1]:8765", "[::1]:0", "localhost:8765"] {
            let addr = parse_loopback_addr(good).unwrap_or_else(|e| panic!("{good}: {e}"));
            assert!(addr.ip().is_loopback(), "{good} -> {addr}");
        }
        let non_loopback = SocketAddr::from(([0, 0, 0, 0], 0));
        let err = bind_loopback(non_loopback).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn origin_and_host_rebinding_checks_reject_non_loopback() {
        for ok in ["http://127.0.0.1", "http://127.0.0.1:8765", "https://localhost:3000", "http://localhost", "http://[::1]", "http://[::1]:8765"] {
            assert!(is_loopback_origin(ok), "{ok} should be allowed");
        }
        for bad in [
            "null",
            "http://evil.com",
            "https://127.0.0.1.evil.com",
            "http://localhost.evil.com",
            "http://localhost@evil.com",
            "http://127.0.0.1:8765/path",
            "http://0.0.0.0:8765",
            "http://[::]:8765",
            "http://127.0.0.1:99999",
            "javascript:alert(1)",
        ] {
            assert!(!is_loopback_origin(bad), "{bad} should be rejected");
        }

        let token = "test-token-0123456789abcdef";
        let (addr, stop, handle) = start_test_server(token);

        let bad_origin = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nOrigin: https://attacker.example\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        );
        assert_eq!(send_raw(addr, bad_origin.as_bytes()).status, 403);

        let bad_host = format!(
            "POST /mcp HTTP/1.1\r\nHost: attacker.example:8765\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        );
        assert_eq!(send_raw(addr, bad_host.as_bytes()).status, 403);

        stop.stop();
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn missing_or_wrong_bearer_token_returns_401() {
        let token = "secret-bearer-token-0123456789abcdef";
        let (addr, stop, handle) = start_test_server(token);
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});

        let missing = post_json(addr, None, None, &init);
        assert_eq!(missing.status, 401);
        assert!(missing.header("www-authenticate").is_some_and(|v| v.starts_with("Bearer")));
        assert!(!missing.body.contains(token));

        let wrong = post_json(addr, Some("wrong-token"), None, &init);
        assert_eq!(wrong.status, 401);
        assert!(!wrong.body.contains(token));

        let dup = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nAuthorization: Bearer {token}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
        );
        assert_eq!(send_raw(addr, dup.as_bytes()).status, 401);

        stop.stop();
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn streamable_http_session_lifecycle_and_delete() {
        let token = "lifecycle-token-0123456789abcdef";
        let (addr, stop, handle) = start_test_server_with_config(HttpConfig::new(token).with_max_body(4096));

        // Non-initialize without session ID -> 400.
        let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
        assert_eq!(post_json(addr, Some(token), None, &ping).status, 400);

        // Initialize creates a session ID.
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        let r = post_json(addr, Some(token), None, &init);
        assert_eq!(r.status, 200);
        let sid = r.header("mcp-session-id").unwrap().to_string();
        assert!(!sid.is_empty());
        assert_eq!(r.json()["result"]["serverInfo"]["name"], "counter");

        // Notification returns 202 Accepted with empty body.
        let notif = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let r = post_json(addr, Some(token), Some(&sid), &notif);
        assert_eq!(r.status, 202);
        assert!(r.body.is_empty());

        // GET /mcp returns 405 Method Not Allowed with Allow header.
        let get_req =
            format!("GET /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\nConnection: close\r\n\r\n");
        let get_resp = send_raw(addr, get_req.as_bytes());
        assert_eq!(get_resp.status, 405);
        assert_eq!(get_resp.header("allow"), Some("POST, DELETE"));

        // Chunked POST works cleanly.
        let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "add", "arguments": {"item": "chunked"}}});
        let payload = call.to_string();
        let chunked = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{payload}\r\n0\r\n\r\n",
            payload.len()
        );
        let chunked_resp = send_raw(addr, chunked.as_bytes());
        assert_eq!(chunked_resp.status, 200);
        assert_eq!(chunked_resp.json()["result"]["content"][0]["text"], r#"{"count":1}"#);

        // Oversized body returns 413 Payload Too Large.
        let too_big = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: 5000\r\nConnection: close\r\n\r\n"
        );
        assert_eq!(send_raw(addr, too_big.as_bytes()).status, 413);

        // DELETE closes only that session.
        let del =
            format!("DELETE /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\nConnection: close\r\n\r\n");
        assert_eq!(send_raw(addr, del.as_bytes()).status, 204);
        assert_eq!(post_json(addr, Some(token), Some(&sid), &ping).status, 404);

        stop.stop();
        handle.join().unwrap().unwrap();
    }

    /// A client that never sends `DELETE` leaves its session behind. When the store is full, a
    /// new client takes the seat of the session unused the longest; it was turned away with 503
    /// until the others had been idle for a day.
    #[test]
    fn a_full_session_store_gives_the_seat_unused_the_longest_to_a_new_client() {
        let token = "session-seats-token-0123456789abcdef";
        let (addr, stop, handle) = start_test_server_with_config(HttpConfig::new(token).with_max_sessions(2));
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        let ping = json!({"jsonrpc": "2.0", "id": 2, "method": "ping"});
        let open = || {
            let r = post_json(addr, Some(token), None, &init);
            assert_eq!(r.status, 200, "{}", r.body);
            r.header("mcp-session-id").unwrap().to_string()
        };
        let status = |session: &str| post_json(addr, Some(token), Some(session), &ping).status;

        let (first, second) = (open(), open());
        // `first` is used again, so `second` is now the one unused the longest.
        assert_eq!(status(&first), 200);
        let third = open();
        assert_eq!(status(&second), 404, "the session unused the longest gave its seat");
        assert_eq!((status(&first), status(&third)), (200, 200), "the other sessions go on");

        stop.stop();
        handle.join().unwrap().unwrap();
    }

    /// Tools that clients share are told of a session when it opens, before its client has the id,
    /// and which sessions are still there: one that has ended is dropped, one that is only quiet
    /// is not (#31720).
    #[test]
    fn a_cancel_reaches_the_call_in_progress_from_its_own_session_only() {
        /// `wait` returns when its flag is set, or after a while says it never was.
        struct Waiting(Option<Arc<AtomicBool>>, mpsc::Sender<()>);
        impl Tools for Waiting {
            fn instructions(&self) -> String {
                String::new()
            }
            fn list(&mut self) -> Vec<Value> {
                vec![tool("wait", "Wait", "Wait for a cancel.", object(json!({}), &[]), Effect::ReadOnly)]
            }
            fn call(&mut self, _: &str, _: &Value) -> Value {
                let _ = self.1.send(());
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(3) {
                    if self.0.as_ref().is_some_and(|f| f.load(Ordering::SeqCst)) {
                        return text_result("cancelled", false);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                text_result("ran to the end", false)
            }
            fn set_cancel_flag(&mut self, flag: Option<Arc<AtomicBool>>) {
                self.0 = flag;
            }
        }
        let token = "cancel-token-0123456789abcdef";
        let config = HttpConfig::new(token);
        let listener = bind_loopback(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = HttpStop::new(addr, Arc::clone(&config.shutdown));
        let (tx, running) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            let info = Info { name: "waiting", title: "Waiting", version: "1.0.0", max_line: 1 << 16 };
            Server::new(info, Waiting(None, tx)).serve_http_listener(listener, config)
        });
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        let open = || post_json(addr, Some(token), None, &init).header("mcp-session-id").unwrap().to_string();
        let (mine, other) = (open(), open());
        let call = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "wait", "arguments": {}}});
        let cancel = json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 7}});
        // Another client's request 7 is not this one: its cancel changes nothing.
        // Nor does a batch that is refused for its size.
        let mut oversized = vec![Value::Null; 1001];
        oversized[0] = cancel.clone();
        let oversized = Value::Array(oversized);
        for (sender, sent, status, expected) in
            [(&other, &cancel, 202, "ran to the end"), (&mine, &oversized, 200, "ran to the end"), (&mine, &cancel, 202, "cancelled")]
        {
            let reply = std::thread::scope(|scope| {
                let waiting = scope.spawn(|| post_json(addr, Some(token), Some(&mine), &call).json());
                running.recv_timeout(Duration::from_secs(5)).unwrap();
                let notified = scope.spawn(|| post_json(addr, Some(token), Some(sender), sent).status);
                let reply = waiting.join().unwrap();
                assert_eq!(notified.join().unwrap(), status);
                reply
            });
            assert_eq!(reply["result"]["content"][0]["text"], expected);
        }
        stop.stop();
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn shared_tools_know_the_open_sessions() {
        #[derive(Clone, Default)]
        struct Known(Arc<Mutex<Vec<String>>>);
        impl Tools for Known {
            fn instructions(&self) -> String {
                String::new()
            }
            fn list(&mut self) -> Vec<Value> {
                Vec::new()
            }
            fn call(&mut self, _: &str, _: &Value) -> Value {
                text_result("", false)
            }
            fn set_session(&mut self, session: &str) {
                let mut known = self.0.lock().unwrap();
                if !known.iter().any(|id| id == session) {
                    known.push(session.into());
                }
            }
            fn keep_sessions(&mut self, open: &dyn Fn(&str) -> bool) {
                self.0.lock().unwrap().retain(|id| open(id));
            }
        }
        let token = "shared-tools-token-0123456789abcdef";
        let config = HttpConfig::new(token);
        let listener = bind_loopback(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = HttpStop::new(addr, Arc::clone(&config.shutdown));
        let known = Known::default();
        let tools = known.clone();
        let handle = std::thread::spawn(move || {
            let info = Info { name: "known", title: "Known", version: "1.0.0", max_line: 1 << 16 };
            Server::new(info, tools).serve_http_listener(listener, config)
        });
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        let open = || post_json(addr, Some(token), None, &init).header("mcp-session-id").unwrap().to_string();
        let (quiet, ended) = (open(), open());
        assert_eq!(*known.0.lock().unwrap(), [quiet.clone(), ended.clone()]);
        let del =
            format!("DELETE /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {ended}\r\nConnection: close\r\n\r\n");
        assert_eq!(send_raw(addr, del.as_bytes()).status, 204);
        let new = open();
        assert_eq!(*known.0.lock().unwrap(), [quiet, new]);
        stop.stop();
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn separate_servers_keep_their_own_tools_and_refuse_to_evict_live_clients() {
        let token = "private-seats-token-0123456789abcdef";
        let config = HttpConfig::new(token).with_max_sessions(2);
        let listener = bind_loopback(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = HttpStop::new(addr, Arc::clone(&config.shutdown));
        let handle = std::thread::spawn(move || {
            Server::serve_http_sessions(listener, config, Duration::from_secs(60), || {
                let info = Info { name: "counter", title: "Counter", version: "1.0.0", max_line: 1 << 16 };
                Ok(Server::new(info, Counter::default()))
            })
        });
        let open = || post_json(addr, Some(token), None, &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}));
        let call = |id: &str, name: &str, args: Value| {
            let rpc = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":args}});
            post_json(addr, Some(token), Some(id), &rpc)
        };
        let count = |id: &str| {
            let reply = call(id, "count", json!({})).json();
            let state: Value = serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
            state["count"].as_u64().unwrap()
        };
        let a = open().header("mcp-session-id").unwrap().to_string();
        let b = open().header("mcp-session-id").unwrap().to_string();
        assert_eq!(call(&a, "add", json!({"item":"a"})).status, 200);
        assert_eq!(open().status, 503);
        assert_eq!((count(&a), count(&b)), (1, 0));
        let del =
            format!("DELETE /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {a}\r\nConnection: close\r\n\r\n");
        assert_eq!(send_raw(addr, del.as_bytes()).status, 204);
        assert_eq!(call(&a, "count", json!({})).status, 404);
        let c = open().header("mcp-session-id").unwrap().to_string();
        assert_eq!((count(&b), count(&c)), (0, 0));
        stop.stop();
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn idle_design_is_dropped_without_further_traffic() {
        let token = "idle-session-token-0123456789abcdef";
        let config = HttpConfig::new(token).with_max_sessions(1);
        let listener = bind_loopback(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = HttpStop::new(addr, Arc::clone(&config.shutdown));
        let (tx, rx) = mpsc::channel::<()>();
        let handle = std::thread::spawn(move || {
            let mut lifetime = Some(tx);
            Server::serve_http_sessions(listener, config, Duration::from_millis(50), || {
                let info = Info { name: "counter", title: "Counter", version: "1.0.0", max_line: 1 << 16 };
                Ok(Server::new(info, Counter { _lifetime: lifetime.take(), ..Counter::default() }))
            })
        });
        let response = post_json(addr, Some(token), None, &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}));
        let id = response.header("mcp-session-id").unwrap();
        // Dropping the tools disconnects the channel. No second client needs to connect.
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Disconnected));
        assert_eq!(post_json(addr, Some(token), Some(id), &json!({"jsonrpc":"2.0","id":2,"method":"ping"})).status, 404);
        stop.stop();
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn queued_and_running_calls_keep_a_design_alive_until_the_last_call_finishes() {
        let mut store = SessionStore::new(1, None);
        let id = store.create().unwrap();
        let ttl = Duration::from_secs(60);
        assert!(store.reserve(&id, ttl));
        // A different client occupies the dispatch thread past the idle deadline.
        store.sessions.get_mut(&id).unwrap().last_used = Instant::now() - ttl;
        store.expire(ttl);
        // This design is still active, so a second call can arrive while the first runs.
        assert!(store.accepts(&id, ttl));
        assert!(store.reserve(&id, ttl));
        store.finish(&id);
        store.sessions.get_mut(&id).unwrap().last_used = Instant::now() - ttl;
        store.expire(ttl);
        assert!(store.accepts(&id, ttl));
        store.finish(&id);
        assert!(store.accepts(&id, ttl));
        store.sessions.get_mut(&id).unwrap().last_used = Instant::now() - ttl;
        assert!(!store.reserve(&id, ttl));
        store.expire(ttl);
        assert!(!store.sessions.contains_key(&id));
    }

    #[test]
    fn only_idle_sessions_are_retired() {
        let mut store = SessionStore::new(2, None);
        let idle = store.create().unwrap();
        let live = store.create().unwrap();
        let ttl = Duration::from_secs(60);
        store.sessions.get_mut(&idle).unwrap().last_used = Instant::now() - ttl;
        store.expire(ttl);
        assert!(!store.touch(&idle));
        assert!(store.touch(&live));
    }

    #[test]
    fn get_and_delete_consume_framed_bodies_before_reusing_connection() {
        let token = "keep-alive-token-0123456789abcdef";
        let (addr, stop, handle) = start_test_server(token);
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        let payload = init.to_string();

        for (method, status) in [("GET", 405), ("DELETE", 204)] {
            for (framing, body) in [("Content-Length: 4", "body"), ("Transfer-Encoding: chunked", "4\r\nbody\r\n0\r\n\r\n")] {
                let session = post_json(addr, Some(token), None, &init);
                let sid = session.header("mcp-session-id").unwrap();
                let request = format!(
                    "{method} /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\n{framing}\r\nConnection: keep-alive\r\n\r\n{body}POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let mut stream = TcpStream::connect(addr).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                stream.write_all(request.as_bytes()).unwrap();
                stream.flush().unwrap();
                let mut reader = BufReader::new(stream);
                let first = read_raw_response(&mut reader);
                assert_eq!(first.status, status, "{method}, {framing}");
                assert_eq!(first.header("connection"), Some("keep-alive"));
                let second = read_raw_response(&mut reader);
                assert_eq!(second.status, 200, "{method}, {framing}");
                assert!(second.header("mcp-session-id").is_some());
            }
        }

        stop.stop();
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn malformed_get_and_delete_bodies_close_the_connection() {
        let token = "bad-body-token-0123456789abcdef";
        let (addr, stop, handle) = start_test_server(token);
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        let session = post_json(addr, Some(token), None, &init);
        let sid = session.header("mcp-session-id").unwrap();

        for method in ["GET", "DELETE"] {
            let request = format!(
                "{method} /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\nContent-Length: 0\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n"
            );
            let response = send_raw(addr, request.as_bytes());
            assert_eq!(response.status, 400, "{method}");
            assert_eq!(response.header("connection"), Some("close"));
        }
        let ping = json!({"jsonrpc": "2.0", "id": 2, "method": "ping"});
        assert_eq!(post_json(addr, Some(token), Some(sid), &ping).status, 200);

        stop.stop();
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn concurrent_http_clients_serialize_cleanly() {
        let token = "concurrent-token-0123456789abcdef";
        let (addr, stop, handle) = start_test_server(token);

        let threads: Vec<_> = (0..6)
            .map(|t| {
                let token = token.to_string();
                std::thread::spawn(move || {
                    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
                    let r = post_json(addr, Some(&token), None, &init);
                    assert_eq!(r.status, 200);
                    let sid = r.header("mcp-session-id").unwrap().to_string();
                    for i in 0..10 {
                        let req = json!({
                            "jsonrpc": "2.0",
                            "id": i + 2,
                            "method": "tools/call",
                            "params": {"name": "add", "arguments": {"item": format!("t{t}-i{i}")}}
                        });
                        let resp = post_json(addr, Some(&token), Some(&sid), &req);
                        assert_eq!(resp.status, 200);
                        assert!(resp.json().get("result").is_some());
                    }
                    let del = format!(
                        "DELETE /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\nConnection: close\r\n\r\n"
                    );
                    assert_eq!(send_raw(addr, del.as_bytes()).status, 204);
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }

        // Verify all 60 serialized updates landed with zero loss or corruption.
        let init = post_json(
            addr,
            Some(token),
            None,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
        );
        let sid = init.header("mcp-session-id").unwrap().to_string();
        let count_resp = post_json(
            addr,
            Some(token),
            Some(&sid),
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "count", "arguments": {}}}),
        );
        assert_eq!(count_resp.status, 200);
        let text = count_resp.json()["result"]["content"][0]["text"].as_str().unwrap().to_string();
        let state: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(state["count"], 60);
        assert_eq!(state["items"].as_array().unwrap().len(), 60);

        stop.stop();
        handle.join().unwrap().unwrap();
    }

    /// At the operating system's thread limit a connection gets a 503 and gives its seat back, and
    /// the server goes on: it used to panic and end (#26214).
    #[test]
    fn a_connection_the_system_gives_no_thread_is_answered_and_the_server_goes_on() {
        let token = "no-thread-token-0123456789abcdef";
        let config = HttpConfig::new(token).with_max_connections(1);
        let refuse = Arc::clone(&config.refuse_threads);
        let (addr, stop, handle) = start_test_server_with_config(config);
        // Served first, so the server is listening before threads run out.
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        assert_eq!(post_json(addr, Some(token), None, &init).status, 200);
        refuse.store(true, Ordering::SeqCst);
        // Nothing is sent, so the answer is read whole, not cut off by a reset. The first
        // connection's thread may still hold the only seat for a moment.
        let mut answer = None;
        for _ in 0..200 {
            let refused = TcpStream::connect(addr).unwrap();
            refused.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let read = read_raw_response(&mut BufReader::new(refused));
            if read.json()["error"] != "too many concurrent connections" {
                answer = Some(read);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let answer = answer.unwrap();
        assert_eq!(answer.status, 503);
        assert_eq!(answer.json()["error"], "no thread to serve this connection");
        refuse.store(false, Ordering::SeqCst);
        // The only seat is free again, so this is served, not turned away as one too many.
        assert_eq!(post_json(addr, Some(token), None, &init).status, 200);
        stop.stop();
        handle.join().unwrap().unwrap();

        // With no thread to accept on, serving fails with the reason instead of panicking.
        let config = HttpConfig::new(token);
        config.refuse_threads.store(true, Ordering::SeqCst);
        let (_, _, handle) = start_test_server_with_config(config);
        let served = handle.join().unwrap();
        assert_eq!(served.map_err(|e| e.kind()), Err(io::ErrorKind::WouldBlock));
    }

    #[test]
    fn a_failed_accept_keeps_the_existing_session_alive() {
        let token = "accept-error-test-token";
        let config = HttpConfig::new(token);
        let errors = Arc::clone(&config.accept_errors);
        let (addr, stop, handle) = start_test_server_with_config(config);
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        let response = post_json(addr, Some(token), None, &init);
        let sid = response.header("mcp-session-id").unwrap().to_string();
        let add = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "add", "arguments": {"item": "unsaved"}}});
        assert_eq!(post_json(addr, Some(token), Some(&sid), &add).status, 200);

        errors.store(1, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(5);
        while errors.load(Ordering::SeqCst) != 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(errors.load(Ordering::SeqCst), 0);
        let count = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "count", "arguments": {}}});
        let response = post_json(addr, Some(token), Some(&sid), &count);
        assert_eq!(response.status, 200);
        let state: Value = serde_json::from_str(response.json()["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(state["items"], json!(["unsaved"]));
        stop.stop();
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn repeated_accept_failures_are_delayed_and_eventually_return_an_error() {
        let shutdown = AtomicBool::new(false);
        let mut attempts = 0;
        let mut pauses = Vec::new();
        let result = accept_with_retry(
            || {
                attempts += 1;
                Err(io::Error::other("listener broken"))
            },
            &shutdown,
            |delay| pauses.push(delay),
        );
        let error = result.unwrap_err();
        assert_eq!(attempts, MAX_ACCEPT_ERRORS);
        assert_eq!(pauses, vec![ACCEPT_ERROR_DELAY; MAX_ACCEPT_ERRORS - 1]);
        assert!(error.to_string().contains("listener broken"));
    }

    #[test]
    fn a_permanent_accept_failure_closes_active_connections_and_returns_an_error() {
        let token = "permanent-accept-error";
        let mut config = HttpConfig::new(token);
        config.accept_error_delay = Duration::ZERO;
        let errors = Arc::clone(&config.accept_errors);
        let shutdown = Arc::clone(&config.shutdown);
        let peer_config = HttpConfig::new(token).with_shutdown(Arc::clone(&shutdown));
        let (peer_addr, peer_stop, peer_handle) = start_test_server_with_config(peer_config);
        let peer_init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        let peer_response = post_json(peer_addr, Some(token), None, &peer_init);
        let peer_sid = peer_response.header("mcp-session-id").unwrap().to_string();
        let add = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "add", "arguments": {"item": "unsaved"}}});
        assert_eq!(post_json(peer_addr, Some(token), Some(&peer_sid), &add).status, 200);
        let (addr, _, handle) = start_test_server_with_config(config);
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}).to_string();
        write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{init}",
            init.len(),
        )
        .unwrap();
        let mut reader = BufReader::new(stream);
        let response = read_raw_response(&mut reader);
        assert_eq!(response.status, 200);
        assert_eq!(response.header("connection"), Some("keep-alive"));

        errors.store(MAX_ACCEPT_ERRORS, Ordering::SeqCst);
        assert_eq!(reader.read(&mut [0; 1]).unwrap(), 0);
        let error = handle.join().unwrap().unwrap_err();
        assert!(error.to_string().contains("injected accept failure"));
        // A fault on this listener is not a caller request to stop its healthy peer.
        assert!(!shutdown.load(Ordering::SeqCst));
        let count = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "count", "arguments": {}}});
        let peer_response = post_json(peer_addr, Some(token), Some(&peer_sid), &count);
        assert_eq!(peer_response.status, 200);
        let state: Value = serde_json::from_str(peer_response.json()["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(state["items"], json!(["unsaved"]));
        peer_stop.stop();
        peer_handle.join().unwrap().unwrap();
    }

    #[test]
    fn a_responsive_listener_resets_the_error_count_and_stop_ends_retries() {
        let shutdown = AtomicBool::new(false);
        let mut attempts = 0;
        let result = accept_with_retry(
            || {
                attempts += 1;
                if attempts == MAX_ACCEPT_ERRORS {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                if attempts == 2 * MAX_ACCEPT_ERRORS - 1 {
                    shutdown.store(true, Ordering::SeqCst);
                }
                Err(io::Error::other("temporary listener fault"))
            },
            &shutdown,
            |_| {},
        );
        assert!(result.unwrap().is_none());
        assert_eq!(attempts, 2 * MAX_ACCEPT_ERRORS - 1);
    }
}
