//! WireViz files: reads the connectors, cables and connections of one, and writes measured cable
//! lengths back into it with every comment and all else as it was.
//!
//! The YAML read is what WireViz files are written in: block and flow maps and lists, quoted,
//! plain and block text, and comments. Anchors, aliases and tags are refused, not misread.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::netlist::{ConnectorMate, ConnectorMeta, ContactPlating, HarnessNetlist, LogicalCable, LogicalConnector, LogicalWire, NetConnection};
use crate::wire_table::{InsulationType, WireGauge};

/// The largest file read (bytes).
pub const MAX_WIREVIZ_BYTES: usize = 8 * 1024 * 1024;
/// The most pins of a connector, or wires of a cable.
pub const MAX_PINS: u32 = 1024;
/// The most wires and connections of a file.
const MAX_ROWS: usize = 100_000;
/// How deep maps and lists may nest.
const MAX_DEPTH: usize = 24;

/// Why a file cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WirevizError {
    /// The line, counted from 1.
    pub line: usize,
    /// What is wrong there.
    pub reason: String,
}

impl fmt::Display for WirevizError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WireViz YAML line {}: {}", self.line, self.reason)
    }
}

impl std::error::Error for WirevizError {}

fn error<T>(line: usize, reason: impl Into<String>) -> Result<T, WirevizError> {
    Err(WirevizError { line: line + 1, reason: reason.into() })
}

// --- YAML ----------------------------------------------------------------------------------------

/// What a character is to the text's structure.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Comma,
    Colon,
    Comment,
    Other,
}

/// Tells structure from text, character by character.
#[derive(Default)]
struct Scanner {
    /// How many flow lists and maps are open.
    depth: usize,
    quote: Option<char>,
    escaped: bool,
    /// A quote just closed, which another like it takes back.
    closed: Option<char>,
    /// Whether a value is under way, so that quotes and brackets are part of it.
    within: bool,
    /// Whether the last character was no space.
    tight: bool,
}

impl Scanner {
    fn step(&mut self, ch: char, next: Option<char>) -> Mark {
        if self.escaped {
            self.escaped = false;
            return Mark::Other;
        }
        if let Some(quote) = self.quote {
            if ch == '\\' && quote == '"' {
                self.escaped = true;
            } else if ch == quote {
                self.quote = None;
                self.closed = Some(quote);
            }
            return Mark::Other;
        }
        let closed = self.closed.take();
        let tight = std::mem::replace(&mut self.tight, !ch.is_whitespace());
        if ch.is_whitespace() {
            return Mark::Other;
        }
        let ends = next.is_none_or(|c| c.is_whitespace() || (self.depth > 0 && matches!(c, ',' | ']' | '}')));
        let within = std::mem::replace(&mut self.within, true);
        match ch {
            '\'' | '"' if !within || (ch == '\'' && closed == Some(ch)) => self.quote = Some(ch),
            '#' if !tight => return Mark::Comment,
            '[' | '{' if !within || self.depth > 0 => {
                self.depth += 1;
                self.within = false;
            }
            ']' | '}' if self.depth > 0 => self.depth -= 1,
            ',' if self.depth > 0 => {
                self.within = false;
                return Mark::Comma;
            }
            // A quoted key needs no space after its colon, as in JSON.
            ':' if ends || closed.is_some() => {
                self.within = false;
                return Mark::Colon;
            }
            '-' if !within && ends => self.within = false,
            _ => {}
        }
        Mark::Other
    }

    fn is_open(&self) -> bool {
        self.depth > 0 || self.quote.is_some()
    }

    /// The line without its comment and the space before that.
    fn clean<'t>(&mut self, line: &'t str) -> &'t str {
        self.tight = false;
        let mut chars = line.char_indices().peekable();
        while let Some((at, ch)) = chars.next() {
            if self.step(ch, chars.peek().map(|(_, c)| *c)) == Mark::Comment {
                self.within = false;
                return line.get(..at).unwrap_or(line).trim_end();
            }
        }
        line.trim_end()
    }
}

/// The places of the marks outside all brackets.
fn marks(text: &str, wanted: Mark) -> Vec<usize> {
    let mut scanner = Scanner::default();
    let mut out = Vec::new();
    // In the middle of a flow list, commas count.
    if wanted == Mark::Comma {
        scanner.depth = 1;
    }
    let outside = scanner.depth;
    let mut chars = text.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        if scanner.step(ch, chars.peek().map(|(_, c)| *c)) == wanted && scanner.depth == outside {
            out.push(at);
            if wanted == Mark::Colon {
                break;
            }
        }
    }
    out
}

/// Splits `key: value` at its colon.
fn split_key(text: &str) -> Option<(&str, &str)> {
    let at = *marks(text, Mark::Colon).first()?;
    Some((text.get(..at)?.trim(), text.get(at + 1..)?.trim()))
}

/// Text without its quotes, its escapes decoded.
fn unquote(raw: &str, line: usize) -> Result<String, WirevizError> {
    let raw = raw.trim();
    if let Some(inner) = raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        return Ok(inner.replace("''", "'"));
    }
    let Some(inner) = raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')) else { return Ok(raw.to_string()) };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let escape = chars.next();
        let digits = match escape {
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            _ => 0,
        };
        let decoded = match escape {
            Some('0') => Some('\0'),
            Some('a') => Some('\u{7}'),
            Some('b') => Some('\u{8}'),
            Some('t' | '\t') => Some('\t'),
            Some('n') => Some('\n'),
            Some('v') => Some('\u{b}'),
            Some('f') => Some('\u{c}'),
            Some('r') => Some('\r'),
            Some('e') => Some('\u{1b}'),
            Some('N') => Some('\u{85}'),
            Some('_') => Some('\u{a0}'),
            Some('L') => Some('\u{2028}'),
            Some('P') => Some('\u{2029}'),
            Some('"' | '\\' | '/' | ' ') => escape,
            _ if digits > 0 => {
                let code: String = chars.by_ref().take(digits).collect();
                let whole = code.len() == digits && code.bytes().all(|b| b.is_ascii_hexdigit());
                u32::from_str_radix(&code, 16).ok().filter(|_| whole).and_then(char::from_u32)
            }
            _ => None,
        };
        let Some(decoded) = decoded else {
            return error(line, format!("the escape \\{} is not read", escape.map(String::from).unwrap_or_default()));
        };
        out.push(decoded);
    }
    Ok(out)
}

/// A value and the line it starts on, counted from 0.
#[derive(Debug)]
struct Node {
    line: usize,
    value: Value,
}

#[derive(Debug)]
enum Value {
    Null,
    Text(String),
    List(Vec<Node>),
    Map(Vec<Entry>),
}

#[derive(Debug)]
struct Entry {
    line: usize,
    /// Whether its key begins its own line.
    own_line: bool,
    key: String,
    node: Node,
    /// The first line after its value, or after its key where that has no lines of its own.
    after: usize,
}

impl Node {
    fn entries(&self) -> &[Entry] {
        match &self.value {
            Value::Map(entries) => entries,
            _ => &[],
        }
    }

    fn get(&self, key: &str) -> Option<&Node> {
        self.entries().iter().find(|e| e.key == key).map(|e| &e.node)
    }

    fn text(&self) -> Option<&str> {
        match &self.value {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    /// The text of a key that has some.
    fn text_of(&self, key: &str) -> Option<String> {
        self.get(key)?.text().filter(|t| !t.is_empty()).map(str::to_string)
    }

    /// The texts of a list, or the one it is.
    fn texts(&self) -> Vec<String> {
        match &self.value {
            Value::List(items) => items.iter().map(|i| i.text().unwrap_or_default().to_string()).collect(),
            Value::Text(text) => vec![text.clone()],
            _ => Vec::new(),
        }
    }
}

/// A line, or more where brackets or quotes run on, without comments.
#[derive(Clone)]
struct Line {
    number: usize,
    /// The first line after it.
    after: usize,
    indent: usize,
    text: String,
    /// Whether it is all of its line, not what follows a list's dash.
    whole: bool,
}

impl Line {
    fn is_item(&self) -> bool {
        self.text == "-" || self.text.starts_with("- ")
    }
}

struct Reader<'t> {
    lines: Vec<&'t str>,
    at: usize,
    /// The line at `at`, where it was read.
    next: Option<Line>,
    /// The first line after the last text taken.
    taken: usize,
}

impl<'t> Reader<'t> {
    fn read(text: &'t str) -> Result<Node, WirevizError> {
        if text.len() > MAX_WIREVIZ_BYTES {
            return error(0, format!("the file is over {} MiB", MAX_WIREVIZ_BYTES >> 20));
        }
        let mut reader = Self { lines: text.trim_start_matches('\u{feff}').lines().collect(), at: 0, next: None, taken: 0 };
        let Some(first) = reader.peek()? else { return Ok(Node { line: 0, value: Value::Null }) };
        let root = reader.block(first.indent, 0)?;
        match reader.peek()? {
            Some(line) => error(line.number, "the indentation does not match the lines above"),
            None => Ok(root),
        }
    }

    fn peek(&mut self) -> Result<Option<Line>, WirevizError> {
        while self.next.is_none() {
            let number = self.at;
            let Some(raw) = self.lines.get(number) else { return Ok(None) };
            let mut scanner = Scanner::default();
            let mut text = scanner.clean(raw).to_string();
            let mut after = number + 1;
            while scanner.is_open() {
                let Some(more) = self.lines.get(after) else { return error(number, "a quote or bracket is not closed") };
                text.push(' ');
                text.push_str(scanner.clean(more).trim_start());
                after += 1;
            }
            let body = text.trim_start_matches(' ');
            if body.is_empty() || (number == 0 && body.starts_with('%')) || body == "---" {
                self.at = after;
                continue;
            }
            if body.starts_with('\t') {
                return error(number, "a tab indents it; YAML takes spaces");
            }
            self.next = Some(Line { number, after, indent: text.len() - body.len(), text: body.to_string(), whole: true });
        }
        Ok(self.next.clone())
    }

    fn take(&mut self, line: &Line) {
        self.at = line.after;
        self.taken = line.after;
        self.next = None;
    }

    /// Reads the map, list or text whose lines start at `indent`.
    fn block(&mut self, indent: usize, depth: usize) -> Result<Node, WirevizError> {
        let Some(first) = self.peek()? else { return Ok(Node { line: self.at, value: Value::Null }) };
        if depth > MAX_DEPTH {
            return error(first.number, "it nests too deep");
        }
        let value = if first.is_item() {
            Value::List(self.items(indent, depth)?)
        } else if split_key(&first.text).is_some() {
            Value::Map(self.entries(indent, depth)?)
        } else {
            self.take(&first);
            return self.inline(&first.text, &first, indent, depth);
        };
        Ok(Node { line: first.number, value })
    }

    fn items(&mut self, indent: usize, depth: usize) -> Result<Vec<Node>, WirevizError> {
        let mut out = Vec::new();
        while let Some(line) = self.peek()? {
            if line.indent != indent || !line.is_item() {
                break;
            }
            let rest = line.text.get(1..).unwrap_or_default();
            let text = rest.trim_start();
            if text.is_empty() {
                self.take(&line);
                out.push(self.below(&line, indent + 1, depth)?);
            } else {
                // What follows the dash is a block of its own, as if it began its line.
                let indent = indent + 1 + rest.len() - text.len();
                self.next = Some(Line { indent, text: text.to_string(), whole: false, ..line });
                out.push(self.block(indent, depth + 1)?);
            }
        }
        Ok(out)
    }

    fn entries(&mut self, indent: usize, depth: usize) -> Result<Vec<Entry>, WirevizError> {
        let mut out = Vec::new();
        let mut keys = BTreeSet::new();
        while let Some(line) = self.peek()? {
            if line.indent != indent || line.is_item() {
                break;
            }
            let Some((key, value)) = split_key(&line.text) else { return error(line.number, "a key and a colon are missing") };
            let key = unquote(key, line.number)?;
            if !keys.insert(key.clone()) {
                return error(line.number, format!("the key {key:?} is given twice"));
            }
            self.take(&line);
            let node = if value.is_empty() {
                // A list may start as far in as its key.
                let least = if self.peek()?.is_some_and(|l| l.is_item()) { indent } else { indent + 1 };
                self.below(&line, least, depth)?
            } else {
                self.inline(value, &line, indent, depth)?
            };
            out.push(Entry { line: line.number, own_line: line.whole, key, node, after: self.taken });
        }
        Ok(out)
    }

    /// The block under a line, if there is one at least so far in.
    fn below(&mut self, line: &Line, least: usize, depth: usize) -> Result<Node, WirevizError> {
        match self.peek()? {
            Some(next) if next.indent >= least => self.block(next.indent, depth + 1),
            _ => Ok(Node { line: line.number, value: Value::Null }),
        }
    }

    /// A value that starts on its key's line, which is `indent` in.
    fn inline(&mut self, text: &str, line: &Line, indent: usize, depth: usize) -> Result<Node, WirevizError> {
        let folds = text.starts_with('>');
        if (folds || text.starts_with('|')) && text.chars().skip(1).all(|c| matches!(c, '+' | '-' | '0'..='9')) {
            return Ok(Node { line: line.number, value: Value::Text(self.block_text(indent, folds)) });
        }
        if text.starts_with(['[', '{', '"', '\'']) {
            return flow(text, line.number, depth);
        }
        let mut text = text.to_string();
        while let Some(more) = self.peek()?.filter(|l| l.indent > indent) {
            if split_key(&more.text).is_some() {
                return error(more.number, "a key cannot follow text");
            }
            text.push(' ');
            text.push_str(&more.text);
            self.take(&more);
        }
        flow(&text, line.number, depth)
    }

    /// The lines of a block text, further in than `indent`.
    fn block_text(&mut self, indent: usize, folds: bool) -> String {
        let mut out = String::new();
        let mut inset = None;
        while let Some(raw) = self.lines.get(self.at) {
            let own = raw.len() - raw.trim_start_matches(' ').len();
            let blank = raw.trim().is_empty();
            if !blank && own <= indent {
                break;
            }
            let line = if blank { "" } else { raw.get((*inset.get_or_insert(own)).min(own)..).unwrap_or_default().trim_end() };
            if folds && !blank && !out.is_empty() && !out.ends_with('\n') {
                out.push(' ');
            } else if !out.is_empty() && !folds || (folds && blank) {
                out.push('\n');
            }
            out.push_str(line);
            self.at += 1;
            if !blank {
                self.taken = self.at;
            }
        }
        out.trim().to_string()
    }
}

/// Reads a value written in one piece.
fn flow(text: &str, line: usize, depth: usize) -> Result<Node, WirevizError> {
    if depth > MAX_DEPTH {
        return error(line, "it nests too deep");
    }
    let text = text.trim();
    let within = |open: char, close: char| text.strip_prefix(open).map(|rest| rest.strip_suffix(close));
    let node = |value| Ok(Node { line, value });
    if text.starts_with(['&', '*', '!']) {
        return error(line, "anchors, aliases and tags are not read");
    }
    if let Some(inner) = within('[', ']') {
        let Some(inner) = inner else { return error(line, "something follows a list's bracket") };
        return node(Value::List(parts(inner).into_iter().map(|item| flow_item(item, line, depth + 1)).collect::<Result<_, _>>()?));
    }
    if let Some(inner) = within('{', '}') {
        let Some(inner) = inner else { return error(line, "something follows a map's bracket") };
        let mut entries = Vec::new();
        for item in parts(inner) {
            entries.push(match split_key(item) {
                Some((key, value)) => flow_entry(key, value, line, depth + 1)?,
                None => flow_entry(item, "", line, depth + 1)?,
            });
        }
        return node(Value::Map(entries));
    }
    node(match text {
        "" | "~" | "null" => Value::Null,
        _ => Value::Text(unquote(text, line)?),
    })
}

fn flow_item(item: &str, line: usize, depth: usize) -> Result<Node, WirevizError> {
    match split_key(item) {
        Some((key, value)) => Ok(Node { line, value: Value::Map(vec![flow_entry(key, value, line, depth + 1)?]) }),
        None => flow(item, line, depth),
    }
}

fn flow_entry(key: &str, value: &str, line: usize, depth: usize) -> Result<Entry, WirevizError> {
    Ok(Entry { line, own_line: false, key: unquote(key, line)?, node: flow(value, line, depth)?, after: line + 1 })
}

/// The items of a flow list between its brackets.
fn parts(inner: &str) -> Vec<&str> {
    let mut from = 0;
    let ends = marks(inner, Mark::Comma).into_iter().chain([inner.len()]);
    let parts: Vec<&str> = ends.filter_map(|end| inner.get(std::mem::replace(&mut from, end + 1)..end)).map(str::trim).collect();
    parts.into_iter().filter(|p| !p.is_empty()).collect()
}

// --- reading -------------------------------------------------------------------------------------

/// A thing in a file that was not taken in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WirevizWarning {
    /// The line, counted from 1.
    pub line: usize,
    /// What was wrong with it.
    pub reason: String,
}

/// What a file says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WirevizImport {
    /// Its connectors, cables and connections.
    pub netlist: HarnessNetlist,
    /// What was not taken in, or looks wrong.
    pub warnings: Vec<WirevizWarning>,
}

/// Reads a length such as `0.62 m`, `620 mm`, `24 in` or `1.5` into metres.
pub fn parse_length_m(raw: &str) -> Option<f64> {
    let text = raw.trim().to_ascii_lowercase();
    let units = [("mm", 0.001), ("cm", 0.01), ("in", 0.0254), ("ft", 0.3048), ("m", 1.0)];
    let (number, scale) = units.into_iter().find_map(|(unit, scale)| Some((text.strip_suffix(unit)?, scale))).unwrap_or((&text, 1.0));
    number.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0).map(|v| v * scale)
}

/// The length a cable declares (m), its number in `length_unit` where it has no unit of its own.
fn declared_length_m(cable: &Node) -> Option<f64> {
    let raw = cable.text_of("length")?;
    match cable.text_of("length_unit") {
        Some(unit) if raw.parse::<f64>().is_ok() => parse_length_m(&format!("{raw} {unit}")),
        _ => parse_length_m(&raw),
    }
}

/// The gauge a cable declares: a number alone is in `gauge_unit`, which is mm² where not given.
fn declared_gauge(cable: &Node, raw: &str) -> Option<WireGauge> {
    if raw.parse::<f64>().is_err() {
        return WireGauge::parse(raw);
    }
    WireGauge::parse(&format!("{raw} {}", cable.text_of("gauge_unit").as_deref().unwrap_or("mm²")))
}

/// A length as it is written into a file: to a millimetre, or finer where it is finer.
fn written_length(metres: f64) -> String {
    let text = format!("{metres:.6}");
    let short = text.trim_end_matches('0').len().max(text.len().saturating_sub(3));
    format!("{} m", text.get(..short).unwrap_or(&text))
}

/// Reads a WireViz file.
///
/// # Errors
///
/// Text that is not YAML, or uses parts of it that are not read, and files over the limits.
pub fn parse_wireviz_yaml(text: &str) -> Result<WirevizImport, WirevizError> {
    let root = Reader::read(text)?;
    let mut import = Import::default();
    if let Some(metadata) = root.get("metadata") {
        import.metadata(metadata);
    }
    for entry in root.get("connectors").map_or(&[][..], Node::entries) {
        import.connector(entry);
    }
    for entry in root.get("cables").map_or(&[][..], Node::entries) {
        import.cable(entry)?;
    }
    if let Some(Node { value: Value::List(sets), .. }) = root.get("connections") {
        for set in sets {
            import.connection_set(set)?;
        }
    }
    Ok(import.out)
}

/// One member of a connection set.
enum Member {
    /// `===` and its like.
    Mated,
    /// A connector or cable and its pins or wires.
    Pins { id: String, pins: Vec<String> },
}

#[derive(Default)]
struct Import {
    out: WirevizImport,
    /// What each connector calls its pins, in order, where the file says.
    pins: BTreeMap<String, Vec<String>>,
    rows: usize,
}

impl Import {
    fn warn(&mut self, line: usize, reason: String) {
        self.out.warnings.push(WirevizWarning { line: line + 1, reason });
    }

    fn count(&mut self, node: &Node, key: &str) -> Option<u32> {
        let node = node.get(key)?;
        match node.text().and_then(|t| t.parse::<u32>().ok()) {
            Some(count) if count <= MAX_PINS => Some(count),
            _ => {
                self.warn(node.line, format!("{key} is not a number up to {MAX_PINS}"));
                None
            }
        }
    }

    fn row(&mut self, line: usize) -> Result<(), WirevizError> {
        self.rows += 1;
        if self.rows > MAX_ROWS { error(line, format!("the file has over {MAX_ROWS} wires and connections")) } else { Ok(()) }
    }

    fn metadata(&mut self, node: &Node) {
        let text = |key: &str| node.text_of(key).unwrap_or_default();
        // Authors are named by role: created, reviewed and so on.
        let authors = node.get("authors").map_or(&[][..], Node::entries);
        let of_author = |key: &str| authors.iter().find_map(|a| a.node.text_of(key)).unwrap_or_default();
        self.out.netlist.metadata = crate::netlist::HarnessMetadata {
            title: text("title"),
            pn: text("pn"),
            revision: text("revision"),
            author: of_author("name"),
            date: of_author("date"),
            notes: text("notes"),
        };
    }

    fn connector(&mut self, entry: &Entry) {
        let (id, node) = (&entry.key, &entry.node);
        let text = |key: &str| node.text_of(key).unwrap_or_default();
        let pinlabels = node.get("pinlabels").map(Node::texts).unwrap_or_default();
        let pins = node.get("pins").map(Node::texts).unwrap_or_default();
        let plating = node.text_of("plating");
        let plated = plating.as_deref().and_then(ContactPlating::parse);
        if let (Some(raw), None) = (&plating, plated) {
            self.warn(entry.line, format!("connector {id}: the plating {raw:?} is not known"));
        }
        let listed = u32::try_from(pinlabels.len().max(pins.len())).unwrap_or(u32::MAX);
        if listed > MAX_PINS {
            self.warn(entry.line, format!("connector {id}: it lists {listed} pins, over {MAX_PINS}, and is left out"));
            return;
        }
        let meta = ConnectorMeta {
            connector_type: text("type"),
            subtype: node.text_of("subtype"),
            manufacturer: text("manufacturer"),
            mpn: text("mpn"),
            terminal_mpn: node.text_of("terminal_mpn"),
            pincount: self.count(node, "pincount").unwrap_or(0).max(listed),
            pinlabels,
            color: node.text_of("color"),
            plating: plated,
            notes: text("notes"),
        };
        if !pins.is_empty() {
            self.pins.insert(id.clone(), pins);
        }
        self.out.netlist.connectors.insert(id.clone(), LogicalConnector { refdes: id.clone(), meta });
    }

    fn cable(&mut self, entry: &Entry) -> Result<(), WirevizError> {
        let (id, node) = (&entry.key, &entry.node);
        let text = |key: &str| node.text_of(key).unwrap_or_default();
        let raw_gauge = node.text_of("gauge");
        let gauge = raw_gauge.as_deref().and_then(|raw| declared_gauge(node, raw));
        if let (Some(raw), None) = (&raw_gauge, gauge) {
            self.warn(entry.line, format!("cable {id}: the gauge {raw:?} is not read"));
        }
        let raw_length = node.text_of("length");
        let declared_length_m = declared_length_m(node);
        if let (Some(raw), None) = (&raw_length, declared_length_m) {
            self.warn(entry.line, format!("cable {id}: the length {raw:?} is not read"));
        }
        let gauge = gauge.unwrap_or_default();
        let cable_type = text("type");
        let insulation = InsulationType::infer_from_description(&cable_type);
        let shield = !matches!(text("shield").to_ascii_lowercase().as_str(), "" | "false" | "no" | "0");
        let colors = node.get("colors").map(Node::texts).unwrap_or_default();
        // A count that is given stands, however many colors are listed.
        let given = self.count(node, "wirecount").filter(|count| *count > 0);
        let wirecount = given.unwrap_or_else(|| u32::try_from(colors.len()).unwrap_or(u32::MAX).max(1));
        if wirecount > MAX_PINS {
            self.warn(entry.line, format!("cable {id}: it lists {wirecount} colors, over {MAX_PINS}, and is left out"));
            return Ok(());
        }
        // Fewer colors than wires start over.
        let mut colors = colors.iter().cycle();
        let mut wires = Vec::new();
        for index in 1..=wirecount {
            self.row(entry.line)?;
            let color = colors.next().filter(|c| !c.is_empty()).map_or_else(|| "BK".to_string(), String::clone);
            wires.push(LogicalWire { index, color, gauge, insulation, od_override_mm: None, shielded: shield });
        }
        let cable = LogicalCable {
            id: id.clone(),
            gauge,
            insulation,
            declared_length_m,
            wirecount,
            wires,
            shield,
            cable_type,
            mpn: text("mpn"),
            notes: text("notes"),
        };
        self.out.netlist.cables.insert(id.clone(), cable);
        Ok(())
    }

    /// Reads a chain of connectors with cables or mates between them.
    fn connection_set(&mut self, node: &Node) -> Result<(), WirevizError> {
        let members: Option<Vec<Member>> = match &node.value {
            Value::List(items) if items.len() >= 3 && items.len() % 2 == 1 => items.iter().map(member).collect(),
            _ => None,
        };
        let Some(members) = members else {
            self.warn(node.line, "the connection is not a connector, a cable and a connector".to_string());
            return Ok(());
        };
        for link in members.windows(3).step_by(2) {
            let [Member::Pins { id: from, pins: from_pins }, between, Member::Pins { id: to, pins: to_pins }] = link else {
                self.warn(node.line, "a mate stands where a connector belongs".to_string());
                continue;
            };
            let (Some(a), Some(b)) = (self.connector_pins(from, from_pins, node.line), self.connector_pins(to, to_pins, node.line)) else {
                continue;
            };
            match between {
                Member::Mated => {
                    self.same_count(&[&a, &b], node.line, &format!("{from} to {to}"));
                    self.row(node.line)?;
                    self.out.netlist.mates.push(ConnectorMate { a_refdes: from.clone(), a_pins: a, b_refdes: to.clone(), b_pins: b });
                }
                Member::Pins { id: cable, pins: wires } => {
                    let Some(wires) = self.cable_wires(cable, wires, node.line) else { continue };
                    if !self.same_count(&[&a, &wires, &b], node.line, &format!("{from} through {cable} to {to}")) {
                        continue;
                    }
                    for ((from_pin, wire_index), to_pin) in a.into_iter().zip(wires).zip(b) {
                        self.row(node.line)?;
                        self.out.netlist.connections.push(NetConnection {
                            from_refdes: from.clone(),
                            from_pin,
                            cable_id: cable.clone(),
                            wire_index,
                            to_refdes: to.clone(),
                            to_pin,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn same_count(&mut self, lists: &[&Vec<u32>], line: usize, what: &str) -> bool {
        let counts: Vec<String> = lists.iter().map(|l| l.len().to_string()).collect();
        let same = lists.windows(2).all(|w| matches!(w, [a, b] if a.len() == b.len()));
        if !same {
            self.warn(line, format!("{what}: the pins and wires do not match up ({})", counts.join(", ")));
        }
        same
    }

    fn connector_pins(&mut self, id: &str, pins: &[String], line: usize) -> Option<Vec<u32>> {
        let Some(meta) = self.out.netlist.connectors.get(id).map(|c| &c.meta) else {
            self.warn(line, format!("no connector is called {id}"));
            return None;
        };
        let place = |of: &[String], pin: &str| of.iter().position(|p| p == pin).and_then(|i| u32::try_from(i + 1).ok());
        let found = match self.pins.get(id) {
            // Numbers are names of pins here.
            Some(names) => expand(pins, |pin| place(names, pin).or_else(|| place(&meta.pinlabels, pin))),
            None => expand(pins, |pin| pin.parse().ok().or_else(|| place(&meta.pinlabels, pin))),
        };
        let count = meta.pincount;
        self.within(id, found, count, line)
    }

    fn cable_wires(&mut self, id: &str, wires: &[String], line: usize) -> Option<Vec<u32>> {
        let Some(cable) = self.out.netlist.cables.get(id) else {
            self.warn(line, format!("no cable is called {id}"));
            return None;
        };
        let (count, colors) = (cable.wirecount, &cable.wires);
        let found = expand(wires, |wire| wire.parse().ok().or_else(|| colors.iter().find(|w| w.color == wire).map(|w| w.index)));
        self.within(id, found, count, line)
    }

    /// The pins found, if all are there; `count` 0 says nothing of that.
    fn within(&mut self, id: &str, found: Result<Vec<u32>, String>, count: u32, line: usize) -> Option<Vec<u32>> {
        let bad = match &found {
            Ok(pins) => pins.iter().find(|p| **p == 0 || (count > 0 && **p > count)).map(u32::to_string),
            Err(pin) => Some(pin.clone()),
        };
        if let Some(pin) = bad {
            self.warn(line, format!("{id} has no pin or wire {pin}"));
            return None;
        }
        found.ok()
    }
}

fn member(node: &Node) -> Option<Member> {
    match &node.value {
        Value::Text(text) => {
            let shaft = text.trim_start_matches('<').trim_end_matches('>');
            let mated = !shaft.is_empty() && (shaft.chars().all(|c| c == '=') || shaft.chars().all(|c| c == '-'));
            Some(if mated { Member::Mated } else { Member::Pins { id: text.clone(), pins: vec!["1".to_string()] } })
        }
        Value::Map(entries) => match entries.as_slice() {
            [entry] => Some(Member::Pins { id: entry.key.clone(), pins: entry.node.texts() }),
            _ => None,
        },
        _ => None,
    }
}

/// The numbers of pins given by name, number or range, or the first that is none of these.
fn expand(pins: &[String], number: impl Fn(&str) -> Option<u32>) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    for pin in pins {
        if let Some(n) = number(pin) {
            out.push(n);
        } else {
            let ends = pin.split_once('-').and_then(|(a, b)| Some((number(a.trim())?, number(b.trim())?)));
            match ends {
                Some((a, b)) if a.max(b) <= MAX_PINS && a <= b => out.extend(a..=b),
                Some((a, b)) if a.max(b) <= MAX_PINS => out.extend((b..=a).rev()),
                _ => return Err(pin.clone()),
            }
        }
        if out.len() > MAX_PINS as usize {
            return Err(pin.clone());
        }
    }
    Ok(out)
}

// --- writing back --------------------------------------------------------------------------------

/// A cable length written into a file.
#[derive(Clone, Debug, PartialEq)]
pub struct WirevizSyncDiff {
    /// The cable's key in `cables`.
    pub cable: String,
    /// The length it had (m), if one could be read.
    pub old_length_m: Option<f64>,
    /// Its length along the route (m).
    pub measured_3d_m: f64,
    /// The length written, to cut it to (m).
    pub cut_length_m: f64,
    /// How much longer that is than it was (mm); 0 where it had none.
    pub delta_mm: f64,
}

/// A file with its cable lengths brought up to date.
#[derive(Clone, Debug, PartialEq)]
pub struct WirevizSync {
    /// The file's text.
    pub text: String,
    /// The lengths written, in the file's order.
    pub diffs: Vec<WirevizSyncDiff>,
    /// The cables with a length to write that the file does not have, or has written in a way that a length
    /// cannot be put into: all on one line, or over several with comments among them.
    pub not_written: Vec<String>,
}

/// Writes cable lengths into a WireViz file. All else in it, comments and spacing too, stays as
/// it was. A cable that had no `length` gets one as its first key.
///
/// # Errors
///
/// As [`parse_wireviz_yaml`].
pub fn sync_wireviz_lengths(
    text: &str,
    cut_lengths_m: &BTreeMap<String, f64>,
    measured_3d_m: &BTreeMap<String, f64>,
) -> Result<WirevizSync, WirevizError> {
    let root = Reader::read(text)?;
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut to_write: BTreeMap<&str, f64> =
        cut_lengths_m.iter().filter(|(_, l)| l.is_finite() && **l >= 0.0).map(|(k, l)| (k.as_str(), *l)).collect();
    let mut diffs = Vec::new();
    for cable in root.get("cables").map_or(&[][..], Node::entries) {
        let Some(&cut) = to_write.get(cable.key.as_str()) else { continue };
        let entries = cable.node.entries();
        let length = entries.iter().find(|e| e.key == "length");
        let at = match (length, entries.first()) {
            (Some(entry), _) | (None, Some(entry)) if entry.own_line => entry.line,
            (None, None) if cable.own_line && matches!(cable.node.value, Value::Null) => cable.line,
            _ => continue,
        };
        if let Some(entry) = length {
            // A value that runs over lines of its own goes as a whole, but no comment goes with it.
            let Some(own) = lines.get_mut(at + 1..entry.after.max(at + 1)) else { continue };
            if !own.is_empty() && (entry.node.text().is_none() || own.iter().any(|l| l.contains('#'))) {
                continue;
            }
            own.iter_mut().for_each(String::clear);
        }
        let cut_text = written_length(cut);
        let cut = parse_length_m(&cut_text).unwrap_or(cut);
        let Some(line) = lines.get_mut(at) else { continue };
        let indent = line.get(..line.len() - line.trim_start().len()).unwrap_or_default().to_string();
        if length.is_some() {
            let cleaned = Scanner::default().clean(line).len();
            let value = marks(line, Mark::Colon).first().map_or(0, |colon| colon + 1);
            let (Some(key), Some(rest)) = (line.get(..value), line.get(cleaned..)) else { continue };
            *line = format!("{key} {cut_text}{rest}");
        } else if entries.is_empty() {
            let open = if line.ends_with('\n') { "" } else { ending };
            line.push_str(&format!("{open}{indent}  length: {cut_text}{ending}"));
        } else {
            line.insert_str(0, &format!("{indent}length: {cut_text}{ending}"));
        }
        let old_length_m = declared_length_m(&cable.node);
        diffs.push(WirevizSyncDiff {
            cable: cable.key.clone(),
            old_length_m,
            measured_3d_m: measured_3d_m.get(&cable.key).copied().unwrap_or(cut),
            cut_length_m: cut,
            delta_mm: old_length_m.map_or(0.0, |old| (cut - old) * 1000.0),
        });
        to_write.remove(cable.key.as_str());
    }
    let written: BTreeSet<&str> = diffs.iter().map(|d| d.cable.as_str()).collect();
    let not_written = cut_lengths_m.keys().filter(|k| !written.contains(k.as_str())).cloned().collect();
    Ok(WirevizSync { text: lines.concat(), diffs, not_written })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_YAML: &str = r#"# Header comment preserved!
metadata:
  title: Sample Umbilical
  pn: HARN-005
  revision: G
  authors:
    Created:
      name: Test ME
      date: 2026-12-19
  notes: |
    Line one of notes.
    Line two of notes.

connectors:
  J_BASE_PDB:
    type: Custom Base Power PDB
    pincount: 4
    mpn: PDB-01
    plating: tin
    pinlabels:
      - TRUNK_12V+
      - TRUNK_GND
      - CANH
      - CANL
  J_BAY_BMI_BASE:
    type: Molex Mini-Fit BMI 8P
    subtype: female
    pincount: 8
    mpn: 15-06-0080
    manufacturer: Molex
    pinlabels: [12V_MOD, GND_PWR, 5V_MOD, GND_SIG, DXL_DATA, IO_1_IR, IO_2_PWM, MOD_DETECT]
  J_BAY_BMI_MOD:
    type: Molex Mini-Fit BMI 8P
    subtype: male
    pincount: 8
    mpn: 15-06-0085
    manufacturer: Molex
  J_SPINE:
    type: Spine PCB
    pincount: 4
    mpn: DCDC-01
    pinlabels: [VBAT+, GND, CANH, CANL]

cables:
  # Dynamic umbilical comment
  W_UMB_PWR:
    gauge: 12 AWG
    length: 0.62 m # hand estimate
    wirecount: 2
    colors: [RD, BK]
    type: Ultra-Flex 680-Strand Silicone (DYNAMIC)
  W_UMB_SIG:
    gauge: 22 AWG
    length: 0.64 m
    wirecount: 2
    colors: [GN, WH]
    shield: true
    type: Shielded Flex Twisted-Pair (DYNAMIC)

connections:
  - [J_BASE_PDB: [1, 2], W_UMB_PWR: [1, 2], J_SPINE: [1, 2]]
  - [J_BASE_PDB: [3, 4], W_UMB_SIG: [1, 2], J_SPINE: [3, 4]]
  - [J_BAY_BMI_BASE: [1-8], ===, J_BAY_BMI_MOD: [1-8]]
"#;

    fn read(text: &str) -> WirevizImport {
        parse_wireviz_yaml(text).unwrap()
    }

    fn lengths<const N: usize>(of: [(&str, f64); N]) -> BTreeMap<String, f64> {
        of.map(|(k, l)| (k.to_string(), l)).into()
    }

    #[test]
    fn a_file_reads_into_a_netlist() {
        let WirevizImport { netlist: net, warnings } = read(SAMPLE_YAML);
        assert_eq!(warnings, []);
        assert_eq!(net.metadata.pn, "HARN-005");
        assert_eq!((net.metadata.author.as_str(), net.metadata.date.as_str()), ("Test ME", "2026-12-19"));
        assert_eq!(net.metadata.notes, "Line one of notes.\nLine two of notes.");
        assert_eq!((net.connectors.len(), net.cables.len(), net.connections.len(), net.mates.len()), (4, 2, 4, 1));
        assert_eq!(net.mates[0].a_pins, [1, 2, 3, 4, 5, 6, 7, 8]);
        let pdb = &net.connectors["J_BASE_PDB"].meta;
        assert_eq!(pdb.plating, Some(ContactPlating::Tin));
        assert_eq!(pdb.pinlabels, ["TRUNK_12V+", "TRUNK_GND", "CANH", "CANL"]);
        let power = &net.cables["W_UMB_PWR"];
        assert_eq!((power.gauge, power.insulation), (WireGauge::Awg(12), InsulationType::Silicone));
        assert!(power.is_marked_dynamic() && net.cables["W_UMB_SIG"].wires[0].shielded);
    }

    #[test]
    fn a_length_is_written_and_all_else_kept() {
        let sync = sync_wireviz_lengths(SAMPLE_YAML, &lengths([("W_UMB_PWR", 0.71), ("W_GONE", 1.0)]), &lengths([("W_UMB_PWR", 0.655)])).unwrap();
        assert_eq!(sync.text, SAMPLE_YAML.replace("0.62 m", "0.710 m"));
        assert_eq!(sync.not_written, ["W_GONE"]);
        assert_eq!(sync.diffs.len(), 1);
        assert!((sync.diffs[0].delta_mm - 90.0).abs() < 1e-6);
        let again = sync_wireviz_lengths(&sync.text, &lengths([("W_UMB_PWR", 0.71)]), &BTreeMap::new()).unwrap();
        assert_eq!((again.text, again.diffs[0].delta_mm), (sync.text, 0.0));
    }

    #[test]
    fn a_missing_length_is_put_in_at_the_files_own_indent() {
        let text = "cables:\r\n   W1:\r\n      # why\r\n      gauge: 22 AWG # x\r\n      notes: |\r\n        length: not this\r\n\r\n   W2: {length: 1 m}\r\n   W3:";
        let sync = sync_wireviz_lengths(text, &lengths([("W1", 0.5), ("W2", 0.5), ("W3", 0.25)]), &BTreeMap::new()).unwrap();
        let expected = text.replace("      gauge", "      length: 0.500 m\r\n      gauge") + "\r\n     length: 0.250 m\r\n";
        assert_eq!(sync.text, expected);
        assert_eq!(sync.not_written, ["W2"]);
        assert_eq!(read(&sync.text).netlist.cables["W3"].declared_length_m, Some(0.25));
    }

    #[test]
    fn other_ways_to_write_a_file_read_the_same() {
        let net = read(
            "connections:\n-\n  - X1: [GND, 'V+']\n  - W1: [WH, 1]\n  - X2: 2-1\n  - ==>\n  - X3: [7,\n      9]\nconnectors:\n    X1:\n        pinlabels:\n        - V+   # plus\n        - GND\n    \"X2\": {pincount: 2, notes: \"a: b, #1\"}\n    X3: {pins: [7, 8, 9], type: Bob's plug}\ncables:\n    W1: {wirecount: 2, colors: [RD, WH], length: 40 cm}\n",
        );
        assert_eq!(net.warnings, []);
        let ends: Vec<_> = net.netlist.connections.iter().map(|c| (c.from_pin, c.wire_index, c.to_pin)).collect();
        assert_eq!(ends, [(2, 2, 2), (1, 1, 1)]);
        assert_eq!(net.netlist.mates[0].b_pins, [1, 3]);
        assert_eq!(net.netlist.connectors["X2"].meta.notes, "a: b, #1");
        assert_eq!(net.netlist.connectors["X3"].meta.connector_type, "Bob's plug");
        assert_eq!(net.netlist.cables["W1"].declared_length_m, Some(0.4));
    }

    #[test]
    fn what_is_not_taken_in_is_said() {
        let of = |link: &str| {
            let out =
                read(&format!("connectors:\n  A: {{pincount: 2}}\n  B: {{pincount: 2}}\ncables:\n  W: {{wirecount: 2}}\nconnections:\n  - {link}\n"));
            assert_eq!(out.netlist.connections, []);
            assert_eq!(out.warnings[0].line, 7);
            out.warnings[0].reason.clone()
        };
        assert!(of("[A: [1, 2], W: [1, 2], B: 1]").contains("(2, 2, 1)"));
        assert!(of("[A: 3, W: 1, B: 1]").contains("A has no pin or wire 3"));
        assert!(of("[A: 1, W: s, B: 1]").contains("W has no pin or wire s"));
        assert!(of("[A: 1, X: 1, B: 1]").contains("no cable is called X"));
        assert!(of("[A: 1, W: 1]").contains("not a connector"));
        let odd = read("cables:\n  W: {wirecount: 4000000000, gauge: fat, length: far}\n");
        assert_eq!((odd.warnings.len(), odd.netlist.cables["W"].wirecount), (3, 1));
    }

    #[test]
    fn numbers_alone_are_in_the_files_units() {
        let cable = |body: &str| read(&format!("cables:\n  W: {{{body}}}\n")).netlist.cables["W"].clone();
        assert_eq!(cable("gauge: 0.25").gauge, WireGauge::Mm2(0.25));
        assert_eq!(cable("gauge: 10").gauge, WireGauge::Mm2(10.0));
        assert_eq!(cable("gauge: 22, gauge_unit: AWG").gauge, WireGauge::Awg(22));
        assert_eq!(cable("gauge: 22 AWG, gauge_unit: mm2").gauge, WireGauge::Awg(22));
        assert_eq!(cable("length: 250, length_unit: mm").declared_length_m, Some(0.25));
        assert_eq!(cable("length: 2 m, length_unit: mm").declared_length_m, Some(2.0));
        let text = "cables:\n  W:\n    length: 250\n    length_unit: mm\n";
        let sync = sync_wireviz_lengths(text, &lengths([("W", 0.3)]), &BTreeMap::new()).unwrap();
        assert!((sync.diffs[0].delta_mm - 50.0).abs() < 1e-9);
        assert_eq!(read(&sync.text).netlist.cables["W"].declared_length_m, Some(0.3));
    }

    #[test]
    fn colors_and_counts_fit_each_other() {
        let colors = |body: &str| {
            let net = read(&format!("cables:\n  W: {{{body}}}\n")).netlist;
            net.cables["W"].wires.iter().map(|w| w.color.clone()).collect::<Vec<_>>()
        };
        assert_eq!(colors("wirecount: 4, colors: [RD, BK]"), ["RD", "BK", "RD", "BK"]);
        assert_eq!(colors("wirecount: 1, colors: [RD, BK]"), ["RD"]);
        assert_eq!(colors("colors: [RD, BK]"), ["RD", "BK"]);
        let many = |n: usize| vec!["1"; n].join(", ");
        let listed = |n: usize| read(&format!("connectors:\n  X: {{pins: [{0}]}}\ncables:\n  W: {{colors: [{0}]}}\n", many(n)));
        assert_eq!(listed(1024).warnings, []);
        let over = listed(1025);
        assert_eq!((over.warnings.len(), over.netlist.connectors.len(), over.netlist.cables.len()), (2, 0, 0));
    }

    #[test]
    fn compact_json_and_escapes_are_read() {
        let net = read(r#"{"cables":{"W":{"wirecount":2,"type":"\u0041\x42 \U0001F600","notes":"a:b"}}}"#).netlist;
        let cable = &net.cables["W"];
        assert_eq!((cable.wirecount, cable.cable_type.as_str(), cable.notes.as_str()), (2, "AB 😀", "a:b"));
        for bad in [r"\q", r"\u12", r"\uD800", r"\x+1"] {
            let error = parse_wireviz_yaml(&format!("a: 1\nb: \"{bad}\"\n")).unwrap_err();
            assert_eq!(error.line, 2, "{bad}: {error}");
        }
    }

    #[test]
    fn a_length_over_several_lines_goes_as_a_whole() {
        for value in [" |\n      0.5 m\n", " >-\n      0.5\n      m\n", "\n      0.5 m\n", " 0.5\n      m\n", " \"0.5\n      m\"\n"] {
            let text = format!("cables:\n  W:\n    length:{value}\n    # kept\n    gauge: 22 AWG\n");
            let sync = sync_wireviz_lengths(&text, &lengths([("W", 0.7104)]), &BTreeMap::new()).unwrap();
            assert_eq!(sync.text, "cables:\n  W:\n    length: 0.7104 m\n\n    # kept\n    gauge: 22 AWG\n", "{value:?}");
            assert!((sync.diffs[0].delta_mm - 210.4).abs() < 1e-6);
            let again = sync_wireviz_lengths(&sync.text, &lengths([("W", 0.7104)]), &BTreeMap::new()).unwrap();
            assert_eq!((again.text, again.diffs[0].delta_mm), (sync.text, 0.0));
        }
        let text = "cables:\n  W:\n    length:\n      0.5 m # by hand\n";
        let sync = sync_wireviz_lengths(text, &lengths([("W", 0.7)]), &BTreeMap::new()).unwrap();
        assert_eq!((sync.text.as_str(), sync.not_written), (text, vec!["W".to_string()]));
    }

    #[test]
    fn text_that_is_no_yaml_is_refused_with_its_line() {
        let line = |text: &str| parse_wireviz_yaml(text).unwrap_err().line;
        assert_eq!(line("cables:\n  W: [1, 2\n"), 2);
        assert_eq!(line("cables:\n  W:\n\tgauge: 1\n"), 3);
        assert_eq!(line("a: 1\na: 2\n"), 2);
        assert_eq!(line("a:\n    b: 1\n  c: 2\n"), 3);
        assert_eq!(line("a: *b\n"), 1);
        assert_eq!(line("a: 1\n  b: 2\n"), 2);
        assert!(parse_wireviz_yaml(&"- ".repeat(5000)).is_err());
        assert!(parse_wireviz_yaml(&format!("a: {}{}", "[".repeat(5000), "]".repeat(5000))).is_err());
        assert_eq!(read(""), WirevizImport::default());
        assert_eq!(read("é: |\n  ü\n ö\n: x\n").warnings, []);
    }

    #[test]
    fn lengths_read_in_their_units() {
        assert_eq!(parse_length_m("620 mm"), Some(0.62));
        assert_eq!(parse_length_m("1.5"), Some(1.5));
        assert_eq!(parse_length_m("10 in"), Some(0.254));
        assert_eq!(parse_length_m("-1 m"), None);
        assert_eq!(parse_length_m("NaN"), None);
    }
}
