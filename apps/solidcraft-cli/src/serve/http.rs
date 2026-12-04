//! Strict HTTP/1.1 parser, response writer, CORS, ETag, and SSE helpers for `solidcraft-cli serve`.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use solidcraft_mcp::http::{is_loopback_host_port, is_loopback_origin};

pub const MAX_BODY_BYTES: usize = 16 << 20;
pub const MAX_UPLOAD_BODY_BYTES: usize = 64 << 20;
const MAX_HEADER_LINE: usize = 8 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_HEADERS: usize = 128;
const MAX_CHUNKS: usize = 65_536;
const MAX_CHUNK_LINE: usize = 128;
const MAX_TRAILER_LINES: usize = 64;
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_POLL: Duration = Duration::from_millis(50);

/// Wrapper around `TcpStream` that bounds idle/request reads and wakes periodically to check shutdown.
pub struct TimedStream {
    socket: TcpStream,
    shutdown: Arc<AtomicBool>,
    deadline: Option<Instant>,
    reading_request: bool,
}

impl TimedStream {
    pub fn new(socket: TcpStream, shutdown: Arc<AtomicBool>) -> Self {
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

    pub fn into_inner(self) -> TcpStream {
        self.socket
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

/// Parsed HTTP/1.1 (or HTTP/1.0) request head.
pub struct RequestHead {
    pub method: String,
    pub path: String,
    pub query: String,
    pub http_1_1: bool,
    pub headers: Vec<(String, String)>,
}

impl RequestHead {
    pub fn header_values<'a, 'b>(&'a self, name: &'b str) -> impl Iterator<Item = &'a str> + use<'a, 'b> {
        self.headers.iter().filter(move |(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn single_header(&self, name: &str) -> Result<Option<&str>, ()> {
        let mut iter = self.header_values(name);
        let Some(first) = iter.next() else {
            return Ok(None);
        };
        if iter.next().is_some() {
            return Err(());
        }
        Ok(Some(first))
    }

    pub fn wants_keep_alive(&self) -> bool {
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

    pub fn bearer_token(&self) -> Result<Option<&str>, ()> {
        let Some(value) = self.single_header("authorization")? else {
            return Ok(None);
        };
        let Some((scheme, rest)) = value.split_once([' ', '\t']) else {
            return Ok(None);
        };
        if !scheme.eq_ignore_ascii_case("bearer") {
            return Ok(None);
        }
        let token = rest.trim_matches([' ', '\t']);
        if token.is_empty() { Ok(None) } else { Ok(Some(token)) }
    }

    pub fn query_params(&self) -> Vec<(String, String)> {
        if self.query.is_empty() {
            return Vec::new();
        }
        self.query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| match pair.split_once('=') {
                Some((k, v)) => (percent_decode(k), percent_decode(v)),
                None => (percent_decode(pair), String::new()),
            })
            .collect()
    }
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub enum HeadError {
    Eof,
    BadRequest(&'static str),
    HeadersTooLarge,
    UnsupportedVersion,
    Io,
}

pub enum BodyError {
    BadRequest(&'static str),
    PayloadTooLarge,
    UnsupportedTransferEncoding,
    Io,
}

enum BodyKind {
    Empty,
    Length(usize),
    Chunked,
}

fn is_header_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~')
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

pub fn read_request_head(reader: &mut BufReader<TimedStream>) -> Result<RequestHead, HeadError> {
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
    let (raw_path, query) = target.split_once('?').map_or((target, ""), |(p, q)| (p, q));
    if raw_path.bytes().any(|b| b.is_ascii_control()) || query.bytes().any(|b| b.is_ascii_control()) {
        return Err(HeadError::BadRequest("invalid control character in request target"));
    }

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
        if value.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
            return Err(HeadError::BadRequest("invalid HTTP header value"));
        }
        let value = value.trim_matches([' ', '\t']).to_string();
        headers.push((name.to_ascii_lowercase(), value));
    }

    Ok(RequestHead { method: method.to_string(), path: raw_path.to_string(), query: query.to_string(), http_1_1, headers })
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

pub fn read_request_body(
    head: &RequestHead,
    reader: &mut BufReader<TimedStream>,
    writer: &mut TcpStream,
    max_body: usize,
    cors_origin: Option<&str>,
) -> Option<Vec<u8>> {
    let body_kind = match classify_body(head, max_body) {
        Ok(kind) => kind,
        Err(BodyError::BadRequest(msg)) => {
            let _ = write_json(writer, 400, "Bad Request", &json!({"error": msg}), &ResponseMeta::close(cors_origin));
            return None;
        }
        Err(BodyError::PayloadTooLarge) => {
            let _ = write_json(writer, 413, "Payload Too Large", &json!({"error": "request body too large"}), &ResponseMeta::close(cors_origin));
            return None;
        }
        Err(BodyError::UnsupportedTransferEncoding) => {
            let _ = write_json(writer, 501, "Not Implemented", &json!({"error": "unsupported Transfer-Encoding"}), &ResponseMeta::close(cors_origin));
            return None;
        }
        Err(BodyError::Io) => return None,
    };

    if head.header_values("expect").any(|v| v.eq_ignore_ascii_case("100-continue"))
        && (writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").is_err() || writer.flush().is_err())
    {
        return None;
    }

    let res = match body_kind {
        BodyKind::Empty => Ok(Vec::new()),
        BodyKind::Length(len) => {
            let mut body = Vec::with_capacity(len.min(64 * 1024));
            let mut limited = reader.by_ref().take(len as u64);
            if limited.read_to_end(&mut body).is_err() || body.len() != len { Err(BodyError::Io) } else { Ok(body) }
        }
        BodyKind::Chunked => read_chunked_body(reader, max_body),
    };

    match res {
        Ok(body) => Some(body),
        Err(BodyError::BadRequest(msg)) => {
            let _ = write_json(writer, 400, "Bad Request", &json!({"error": msg}), &ResponseMeta::close(cors_origin));
            None
        }
        Err(BodyError::PayloadTooLarge) => {
            let _ = write_json(writer, 413, "Payload Too Large", &json!({"error": "request body too large"}), &ResponseMeta::close(cors_origin));
            None
        }
        Err(BodyError::UnsupportedTransferEncoding) => {
            let _ = write_json(writer, 501, "Not Implemented", &json!({"error": "unsupported Transfer-Encoding"}), &ResponseMeta::close(cors_origin));
            None
        }
        Err(BodyError::Io) => None,
    }
}

/// Rejects any nonempty or chunked request body on bodyless routes without buffering payload bytes.
pub fn ensure_empty_body(head: &RequestHead, writer: &mut TcpStream, cors_origin: Option<&str>) -> bool {
    match classify_body(head, 0) {
        Ok(BodyKind::Empty | BodyKind::Length(0)) => true,
        Ok(BodyKind::Length(_) | BodyKind::Chunked) | Err(BodyError::PayloadTooLarge) => {
            let _ = write_json(
                writer,
                413,
                "Payload Too Large",
                &json!({"error": "request body not allowed on this route"}),
                &ResponseMeta::close(cors_origin),
            );
            false
        }
        Err(BodyError::BadRequest(msg)) => {
            let _ = write_json(writer, 400, "Bad Request", &json!({"error": msg}), &ResponseMeta::close(cors_origin));
            false
        }
        Err(BodyError::UnsupportedTransferEncoding) => {
            let _ = write_json(writer, 501, "Not Implemented", &json!({"error": "unsupported Transfer-Encoding"}), &ResponseMeta::close(cors_origin));
            false
        }
        Err(BodyError::Io) => false,
    }
}

/// CORS and Host/Origin policy for `solidcraft-cli serve`.
#[derive(Clone, Debug)]
pub struct CorsPolicy {
    pub allowed_origins: Vec<String>,
    pub is_loopback_listener: bool,
}

impl CorsPolicy {
    pub fn check_host(&self, head: &RequestHead) -> Result<Option<String>, (u16, &'static str)> {
        match head.single_header("host") {
            Ok(Some(host)) => {
                if self.is_loopback_listener {
                    if is_loopback_host_port(host) { Ok(Some(host.to_string())) } else { Err((403, "forbidden Host header")) }
                } else if host.is_empty() || host.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control()) {
                    Err((400, "invalid Host header"))
                } else {
                    Ok(Some(host.to_string()))
                }
            }
            Ok(None) if !head.http_1_1 => Ok(None),
            Ok(None) => Err((400, "missing Host header")),
            Err(()) => Err((400, "duplicate Host header")),
        }
    }

    pub fn check_origin(&self, head: &RequestHead, host: Option<&str>) -> Result<Option<String>, (u16, &'static str)> {
        let origin = match head.single_header("origin") {
            Ok(Some(o)) => o,
            Ok(None) => return Ok(None),
            Err(()) => return Err((400, "duplicate Origin header")),
        };
        if origin.is_empty() || origin.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace()) {
            return Err((403, "forbidden Origin header"));
        }
        if self.allowed_origins.iter().any(|a| a == "*") {
            return Ok(Some("*".to_string()));
        }
        if self.allowed_origins.iter().any(|a| a.eq_ignore_ascii_case(origin)) {
            return Ok(Some(origin.to_string()));
        }
        if is_loopback_origin(origin) {
            return Ok(Some(origin.to_string()));
        }
        if !self.is_loopback_listener
            && let Some(host_val) = host
            && origin_authority(origin).is_some_and(|auth| auth.eq_ignore_ascii_case(host_val))
        {
            return Ok(Some(origin.to_string()));
        }
        Err((403, "forbidden Origin header"))
    }
}

fn origin_authority(origin: &str) -> Option<&str> {
    let rest = if origin.len() >= 7 && origin.is_char_boundary(7) && origin[..7].eq_ignore_ascii_case("http://") {
        &origin[7..]
    } else if origin.len() >= 8 && origin.is_char_boundary(8) && origin[..8].eq_ignore_ascii_case("https://") {
        &origin[8..]
    } else {
        return None;
    };
    if rest.is_empty() || rest.bytes().any(|b| matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\')) {
        return None;
    }
    Some(rest)
}

#[derive(Clone, Debug)]
pub struct ResponseMeta {
    pub keep_alive: bool,
    pub cors_origin: Option<String>,
    pub etag: Option<String>,
    pub cache_control: &'static str,
    pub session_id: Option<String>,
    pub allow: Option<&'static str>,
}

impl ResponseMeta {
    pub fn new(keep_alive: bool, cors_origin: Option<&str>) -> Self {
        Self { keep_alive, cors_origin: cors_origin.map(str::to_string), etag: None, cache_control: "no-store", session_id: None, allow: None }
    }

    pub fn close(cors_origin: Option<&str>) -> Self {
        Self::new(false, cors_origin)
    }

    pub fn with_etag(mut self, etag: String) -> Self {
        self.etag = Some(etag);
        self.cache_control = "no-cache";
        self
    }

    pub fn with_session_id(mut self, sid: Option<String>) -> Self {
        self.session_id = sid;
        self
    }

    pub fn with_allow(mut self, allow: &'static str) -> Self {
        self.allow = Some(allow);
        self
    }
}

fn connection_header(keep_alive: bool) -> &'static str {
    if keep_alive { "keep-alive" } else { "close" }
}

pub fn write_all_deadline(writer: &mut TcpStream, mut data: &[u8], timeout: Duration) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    while !data.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "socket write timed out"));
        }
        writer.set_write_timeout(Some(remaining))?;
        match writer.write(data) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "failed to write whole response")),
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    writer.flush()
}

pub fn push_cors_headers(buf: &mut Vec<u8>, cors_origin: Option<&str>) {
    if let Some(origin) = cors_origin {
        let _ = write!(
            buf,
            "Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Methods: GET, POST, DELETE, OPTIONS\r\nAccess-Control-Allow-Headers: Authorization, Content-Type, Accept, Mcp-Session-Id, MCP-Protocol-Version, If-None-Match\r\nAccess-Control-Expose-Headers: ETag, Mcp-Session-Id\r\nVary: Origin\r\n"
        );
    }
}

pub fn write_bytes(writer: &mut TcpStream, status: u16, reason: &str, content_type: &str, body: &[u8], meta: &ResponseMeta) -> io::Result<()> {
    let mut buf = Vec::with_capacity(256 + body.len());
    let _ = write!(
        buf,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: {}\r\nConnection: {}\r\n",
        body.len(),
        meta.cache_control,
        connection_header(meta.keep_alive),
    );
    if let Some(etag) = &meta.etag {
        let _ = write!(buf, "ETag: {etag}\r\n");
    }
    if let Some(sid) = &meta.session_id {
        let _ = write!(buf, "Mcp-Session-Id: {sid}\r\n");
    }
    if let Some(allow) = meta.allow {
        let _ = write!(buf, "Allow: {allow}\r\n");
    }
    push_cors_headers(&mut buf, meta.cors_origin.as_deref());
    buf.extend_from_slice(b"\r\n");
    buf.extend_from_slice(body);
    write_all_deadline(writer, &buf, WRITE_TIMEOUT)
}

pub fn write_json(writer: &mut TcpStream, status: u16, reason: &str, body: &Value, meta: &ResponseMeta) -> io::Result<()> {
    let payload = serde_json::to_vec(body).map_err(io::Error::other)?;
    write_bytes(writer, status, reason, "application/json", &payload, meta)
}

pub fn write_empty(writer: &mut TcpStream, status: u16, reason: &str, meta: &ResponseMeta) -> io::Result<()> {
    let mut buf = Vec::with_capacity(256);
    let _ = write!(
        buf,
        "HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nCache-Control: {}\r\nConnection: {}\r\n",
        meta.cache_control,
        connection_header(meta.keep_alive),
    );
    if let Some(etag) = &meta.etag {
        let _ = write!(buf, "ETag: {etag}\r\n");
    }
    if let Some(sid) = &meta.session_id {
        let _ = write!(buf, "Mcp-Session-Id: {sid}\r\n");
    }
    if let Some(allow) = meta.allow {
        let _ = write!(buf, "Allow: {allow}\r\n");
    }
    push_cors_headers(&mut buf, meta.cors_origin.as_deref());
    buf.extend_from_slice(b"\r\n");
    write_all_deadline(writer, &buf, WRITE_TIMEOUT)
}

pub fn write_mcp_sse_single(writer: &mut TcpStream, session_id: Option<&str>, body: &Value, meta: &ResponseMeta) -> io::Result<()> {
    let json_text = body.to_string();
    let payload = format!("event: message\ndata: {json_text}\n\n");
    let mut meta = meta.clone();
    meta.session_id = session_id.map(str::to_string);
    write_bytes(writer, 200, "OK", "text/event-stream", payload.as_bytes(), &meta)
}

pub fn write_unauthorized(writer: &mut TcpStream, cors_origin: Option<&str>) -> io::Result<()> {
    let payload = br#"{"error":"unauthorized"}"#;
    let mut buf = Vec::with_capacity(256 + payload.len());
    let _ = write!(
        buf,
        "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer realm=\"solidcraft-serve\"\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        payload.len(),
    );
    push_cors_headers(&mut buf, cors_origin);
    buf.extend_from_slice(b"\r\n");
    buf.extend_from_slice(payload);
    write_all_deadline(writer, &buf, WRITE_TIMEOUT)
}

pub fn write_sse_headers(writer: &mut TcpStream, cors_origin: Option<&str>) -> io::Result<()> {
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: close\r\n");
    push_cors_headers(&mut buf, cors_origin);
    buf.extend_from_slice(b"\r\n: ok\n\n");
    write_all_deadline(writer, &buf, WRITE_TIMEOUT)
}

pub fn write_sse_event(writer: &mut TcpStream, event: &str, data: &Value) -> io::Result<()> {
    let payload = format!("event: {event}\ndata: {data}\n\n");
    write_all_deadline(writer, payload.as_bytes(), WRITE_TIMEOUT)
}

pub fn write_sse_comment(writer: &mut TcpStream, comment: &str) -> io::Result<()> {
    let payload = format!(": {comment}\n\n");
    write_all_deadline(writer, payload.as_bytes(), WRITE_TIMEOUT)
}

pub fn close_stream(stream: &TcpStream) {
    let _ = stream.shutdown(Shutdown::Both);
}

pub fn is_json_content_type(value: &str) -> bool {
    value.split(';').next().is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum McpPostFormat {
    Json,
    Sse,
}

fn accept_range(current: &mut Option<(u8, bool)>, specificity: u8, accepted: bool) {
    match *current {
        Some((previous, _)) if previous > specificity => {}
        Some((previous, was_accepted)) if previous == specificity => *current = Some((specificity, was_accepted || accepted)),
        _ => *current = Some((specificity, accepted)),
    }
}

pub fn negotiate_mcp_post_format(accept: Option<&str>) -> Option<McpPostFormat> {
    let Some(raw) = accept.map(str::trim).filter(|s| !s.is_empty()) else {
        return Some(McpPostFormat::Json);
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
        Some(McpPostFormat::Json)
    } else if accepts_sse.is_some_and(|(_, accepted)| accepted) {
        Some(McpPostFormat::Sse)
    } else {
        None
    }
}

/// Checks whether an `If-None-Match` header matches `current_etag` (e.g. `"rev-1"`).
pub fn etag_matches(header_value: &str, current_etag: &str) -> bool {
    let current_unquoted = current_etag.trim_matches('"');
    for raw in header_value.split(',') {
        let item = raw.trim();
        if item == "*" {
            return true;
        }
        let item = item.strip_prefix("W/").unwrap_or(item).trim();
        if item == current_etag || item.trim_matches('"') == current_unquoted {
            return true;
        }
    }
    false
}
