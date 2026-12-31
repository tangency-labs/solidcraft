//! ISO 10303-21 ("Part 21") exchange structure parser: the HEADER and the DATA section's entity
//! instances, simple (`#1=NAME(...)`) and complex (`#2=(A(...) B(...))`), with the string escapes
//! decoded (`\X\hh`, `\X2\…\X0\`, `\X4\…\X0\`, `\S\c`, `\\`). Written from the public ISO 10303-21
//! specification.
//!
//! Input is hostile: the text size ([`MAX_BYTES`]), the entity count ([`MAX_ENTITIES`]), the record
//! count ([`MAX_RECORDS`]), the parameter count ([`MAX_PARAMS`]), the parameter nesting depth
//! (`MAX_DEPTH`, private) and the parts of a complex instance (`MAX_COMPLEX_PARTS`, private) are
//! capped, nothing is allocated from a count read out of the file (lists grow as their items are
//! read), and every refusal is an [`Error`], never a panic.
//!
//! Origin: SolidCraft's `crates/step/src/p21.rs` at `a5b71ca2` (MIT OR Apache-2.0). This is
//! solidcore's one Part 21 implementation (`step-import`'s `part21.rs` is gone, #14123).
//!
//! Deviations from SolidCraft: [`Exchange::entities`] is a `BTreeMap` (was a `HashMap`), so
//! iterating it is in id order on every platform; what is stored and which definition wins a
//! duplicate id are unchanged. The complex-instance part limit is the named `MAX_COMPLEX_PARTS`
//! (was the literal 64). Otherwise only lint-driven rewrites that keep the same result (`map_or`,
//! `u32::from`, or-patterns, the error line number counted as the newline-split pieces) and doc
//! comments on every public item.
//!
//! Changed in review (#2591): a parse refuses with a typed [`Error`] (the messages are
//! SolidCraft's); unterminated `\X2\`/`\X4\` runs decode in linear time; the parameter count is
//! capped ([`MAX_PARAMS`]), so is the record count ([`MAX_RECORDS`]), and a repeated id counts
//! against [`MAX_ENTITIES`]; a number with no digit and an integer beyond i64 are refused; a
//! leading byte order mark is skipped; `\S\` before a UTF-8 character is kept as written.
//! Progress counts repeated instances too, so duplicate identifiers cannot suppress cancellation.
//!
//! Limit: ANCHOR, REFERENCE and SIGNATURE sections (edition 3) are skipped without resolving
//! references or interpreting metadata. The section terminator must be outside quoted data,
//! resource identifiers and comments.

use std::cell::Cell;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::num::IntErrorKind;

use super::short_names::SHORT_NAMES;

mod edition_two;
pub use edition_two::{check_edition_two, check_edition_two_records};

/// Largest STEP text [`parse`] and [`parse_with`] read. A caller whose user raised the limit
/// passes its own to [`parse_with_max_bytes`] (SolidCraft's Preferences › General › Largest file
/// to open, #13329).
pub const MAX_BYTES: usize = 512 << 20;
/// Fewest bytes of text a real file spends on one parameter, its separator counted.
///
/// The count limits follow the size limit at this density, so every file of a real density that
/// is within the size limit is read (#15588: a 350 MB file was refused for its parameter count
/// although the size limit is 512 MB). The densest corpus file (NIST
/// `nist_stc_09_asme1_ap242-e3.stp`) spends about 5.4 bytes a parameter; CAD exports run about
/// 9 to 14.
const BYTES_PER_PARAM: usize = 4;
/// Fewest bytes of text a real file spends on one entity instance or record. The densest corpus
/// files spend about 38 bytes an instance (`#123=VERTEX_POINT('',#122);` is 28).
const BYTES_PER_RECORD: usize = 16;
/// The most of any count on a 32-bit target (wasm32), whose address space is 4 GB: the counts
/// there stay where they held the parsed records and parameters to under 1 GB. A browser can't
/// hold the parse of a file dense enough to reach them, so it is refused instead of running out
/// of memory.
const MAX_COUNT: usize = if cfg!(target_pointer_width = "32") {
    20_000_000
} else {
    usize::MAX
};
/// Most entity instances in one file, a repeated id counted each time: one for every
/// [`BYTES_PER_RECORD`] bytes of [`MAX_BYTES`].
pub const MAX_ENTITIES: usize = min(MAX_BYTES / BYTES_PER_RECORD, MAX_COUNT);
/// Deepest parameter list nesting.
const MAX_DEPTH: usize = 64;
/// A complex instance is refused when more than this many of its parts have been read and
/// another follows.
const MAX_COMPLEX_PARTS: usize = 64;
/// Most records in one file's DATA sections, each part of a complex instance counted: one for
/// every [`BYTES_PER_RECORD`] bytes of [`MAX_BYTES`].
///
/// A record holds no parameter when its list is empty, so [`MAX_PARAMS`] does not bound them:
/// `A()` is three bytes and its [`Record`] 48 (on a 64-bit target) plus its name. This cap holds
/// the record slots to about three times the size of the text.
pub const MAX_RECORDS: usize = min(MAX_BYTES / BYTES_PER_RECORD, MAX_COUNT);
/// Most parameters in one file, nested ones and the header's included: one for every
/// [`BYTES_PER_PARAM`] bytes of [`MAX_BYTES`].
///
/// [`MAX_BYTES`] alone does not bound memory: `$,` is two bytes and its [`Param`] 48 (on a
/// 64-bit target), so a hostile text could ask for 24 times its size. The default parse also
/// holds its counts to the same density of its own text. [`parse_compact_with`] permits denser
/// aggregates with twice the memory estimate, retaining this absolute count limit.
pub const MAX_PARAMS: usize = min(MAX_BYTES / BYTES_PER_PARAM, MAX_COUNT);

/// Most memory reading a STEP text takes, for each byte of the text: the text, its parse and the
/// topology read from that. Measured on a 200 MB file of real density (a corpus part repeated
/// 238 times): the parse peaked at 11 times the text, and opening it in SolidCraft at 26 to 30
/// times. A hostile text can't pass it: its counts are held to [`BYTES_PER_PARAM`] and
/// [`BYTES_PER_RECORD`] of its length.
/// [`parse_with_budget`] refuses a text whose reading would need more than the memory it is given.
pub const PEAK_PER_BYTE: usize = 32;

const fn min(a: usize, b: usize) -> usize {
    if a < b { a } else { b }
}

/// The text size, the counts and the memory a parse refuses beyond: [`MAX_BYTES`],
/// [`MAX_ENTITIES`], [`MAX_RECORDS`] and [`MAX_PARAMS`] by default, all raised together when a
/// caller raises the size ([`Limits::for_bytes`]), smaller in tests so a limit is reached with a
/// short text. `memory` is what the caller can spare for the reading, in bytes (no limit by
/// default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limits {
    bytes: usize,
    entities: usize,
    records: usize,
    params: usize,
    bytes_per_param: usize,
    memory: usize,
}

const LIMITS: Limits = Limits {
    bytes: MAX_BYTES,
    entities: MAX_ENTITIES,
    records: MAX_RECORDS,
    params: MAX_PARAMS,
    bytes_per_param: BYTES_PER_PARAM,
    memory: usize::MAX,
};

impl Limits {
    /// The limits for a text of up to `max_bytes` (never below the defaults). The counts follow
    /// the size at [`BYTES_PER_PARAM`] and [`BYTES_PER_RECORD`] (at most [`MAX_COUNT`]), so a
    /// file of a real density is read whenever its size is, and the memory they bound stays the
    /// same multiple of the text's size.
    fn for_bytes(max_bytes: usize) -> Self {
        Self::at_density(max_bytes.max(MAX_BYTES))
    }

    /// The limits for a text of up to `bytes`, the counts at [`BYTES_PER_PARAM`] and
    /// [`BYTES_PER_RECORD`] (at most [`MAX_COUNT`]).
    fn at_density(bytes: usize) -> Self {
        Self {
            bytes,
            entities: min(bytes / BYTES_PER_RECORD, MAX_COUNT),
            records: min(bytes / BYTES_PER_RECORD, MAX_COUNT),
            params: min(bytes / BYTES_PER_PARAM, MAX_COUNT),
            bytes_per_param: BYTES_PER_PARAM,
            memory: usize::MAX,
        }
    }

    /// These limits for a text of `len` bytes: the counts no more than a real file of that length
    /// holds, so the memory a parse takes follows the text it reads, not only the size limit.
    fn for_text(self, len: usize) -> Self {
        let own = Self::at_density(len);
        Self {
            entities: min(self.entities, own.entities),
            records: min(self.records, own.records),
            params: min(self.params, min(len / self.bytes_per_param, MAX_COUNT)),
            ..self
        }
    }
}

/// A parameter value.
#[derive(Clone, Debug, PartialEq)]
pub enum Param {
    /// An integer.
    Int(i64),
    /// A real (`1.`, `1.5E1`, `1.E-3`).
    Real(f64),
    /// A string, its escapes decoded.
    Str(String),
    /// `.NAME.` (`.T.`/`.F.` included).
    Enum(String),
    /// An entity instance name, `#n`.
    Ref(u64),
    /// `(a, b, ...)`.
    List(Vec<Param>),
    /// `NAME(params)` (a typed value such as `LENGTH_MEASURE(1.)`).
    Typed(String, Vec<Param>),
    /// `"hex"`, the text between the quotes as written.
    Binary(String),
    /// `$`
    Null,
    /// `*`
    Derived,
}

impl Param {
    /// A finite real, an integer as a real, or a typed value holding one of them.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Param::Real(x) => Some(*x).filter(|x| x.is_finite()),
            Param::Int(i) => Some(*i as f64),
            Param::Typed(_, v) if v.len() == 1 => v.first().and_then(Param::as_f64),
            _ => None,
        }
    }
    /// An integer, or a real with no fraction below `9e15` in magnitude.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Param::Int(i) => Some(*i),
            Param::Real(x) if x.fract() == 0.0 && x.abs() < 9e15 => Some(*x as i64),
            _ => None,
        }
    }
    /// The id of an entity reference.
    pub fn as_ref_id(&self) -> Option<u64> {
        match self {
            Param::Ref(r) => Some(*r),
            _ => None,
        }
    }
    /// The text of a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Param::Str(s) => Some(s),
            _ => None,
        }
    }
    /// The name of an enumeration, without its dots.
    pub fn as_enum(&self) -> Option<&str> {
        match self {
            Param::Enum(s) => Some(s),
            _ => None,
        }
    }
    /// `.T.` → true, `.F.` → false (`.U.` and anything else → None).
    pub fn as_bool(&self) -> Option<bool> {
        match self.as_enum()? {
            "T" => Some(true),
            "F" => Some(false),
            _ => None,
        }
    }
    /// The items of a list.
    pub fn as_list(&self) -> Option<&[Param]> {
        match self {
            Param::List(v) => Some(v),
            _ => None,
        }
    }
}

/// One record of an entity instance: a simple instance has one, a complex one several.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The entity type name, upper case.
    pub name: String,
    /// The record's parameters, in file order.
    pub params: Vec<Param>,
}

/// An entity instance.
#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    /// Its records, in file order.
    pub records: Vec<Record>,
}

impl Entity {
    /// Whether the instance has more than one record.
    pub fn is_complex(&self) -> bool {
        self.records.len() > 1
    }
    /// Name of a simple instance (the first record of a complex one).
    pub fn name(&self) -> &str {
        self.records.first().map_or("", |r| r.name.as_str())
    }
    /// Parameters of the record called `name`.
    pub fn record(&self, name: &str) -> Option<&[Param]> {
        self.records
            .iter()
            .find(|r| r.name == name)
            .map(|r| r.params.as_slice())
    }
    /// Whether the instance has a record called `name`.
    pub fn has(&self, name: &str) -> bool {
        self.records.iter().any(|r| r.name == name)
    }
    /// Parameters of a simple instance.
    pub fn params(&self) -> &[Param] {
        self.records.first().map_or(&[], |r| r.params.as_slice())
    }
}

/// The HEADER section's file description and file name, as written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    /// `FILE_DESCRIPTION` lines.
    pub descriptions: Vec<String>,
    /// `FILE_DESCRIPTION` implementation level.
    pub implementation_level: String,
    /// `FILE_NAME` name.
    pub file_name: String,
    /// `FILE_NAME` time stamp.
    pub time_stamp: String,
    /// `FILE_NAME` authors.
    pub authors: Vec<String>,
    /// `FILE_NAME` organizations.
    pub organizations: Vec<String>,
    /// `FILE_NAME` preprocessor version.
    pub preprocessor_version: String,
    /// `FILE_NAME` originating system.
    pub originating_system: String,
    /// `FILE_NAME` authorization.
    pub authorization: String,
}

/// A parsed exchange file.
#[derive(Clone, Debug, Default)]
pub struct Exchange {
    /// The HEADER's description and file name, field by field.
    pub header: Header,
    /// `FILE_SCHEMA` names.
    pub schemas: Vec<String>,
    /// `FILE_NAME` originating system.
    pub originating_system: String,
    /// `FILE_NAME` preprocessor version.
    pub preprocessor: String,
    /// `FILE_DESCRIPTION` text, its lines joined by a space.
    pub description: String,
    /// The DATA sections' entity instances by id.
    pub entities: BTreeMap<u64, Entity>,
    /// Geometry reads a conversion based unit's factor from the first record of a complex factor,
    /// as it did before #33773, instead of from the record that holds its value: an inch written
    /// so then has no size and reads as 1 mm. For the parts of a design saved with that reading,
    /// which keep their size. [`parse`] leaves it off.
    pub first_record_factors: bool,
    /// Ids defined more than once (the first definition is kept).
    pub duplicates: Vec<u64>,
    /// Length of the text this exchange was parsed from, in bytes, counted before a leading
    /// byte order mark is stripped. Zero from [`Default`].
    pub source_bytes: usize,
}

impl Exchange {
    /// The entity instance `#id`.
    pub fn get(&self, id: u64) -> Option<&Entity> {
        self.entities.get(&id)
    }

    /// The original label shared by every listed face, including repeated source faces.
    /// Missing, empty, `NONE` or different labels give no common name.
    pub fn common_face_name(&self, faces: &[u64]) -> Option<&str> {
        let (first, rest) = faces.split_first()?;
        let name = self.face_name(*first)?;
        rest.iter()
            .all(|face| self.face_name(*face) == Some(name))
            .then_some(name)
    }

    fn face_name(&self, mut id: u64) -> Option<&str> {
        // Match the topology reader's limit of four nested oriented uses. Labels belong
        // to the underlying face, not to its oriented wrapper.
        for _ in 0..=4 {
            let e = self.get(id)?;
            match e.name() {
                "ORIENTED_FACE" => id = e.params().get(2)?.as_ref_id()?,
                "ADVANCED_FACE" | "FACE_SURFACE" | "FACE" => {
                    let name = e.params().first()?.as_str()?.trim();
                    return (!name.is_empty() && !name.eq_ignore_ascii_case("none"))
                        .then_some(name);
                }
                _ => return None,
            }
        }
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Strict,
    Recover,
    AllowEarlyEnd,
}

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
    mode: Mode,
    // Set only between a DATA assignment's '=' and its terminating ';'.
    pending: Option<u64>,
    /// Parameters read so far, header and data.
    params: usize,
    /// The most parameters to read.
    max_params: usize,
    /// DATA records read so far.
    records: usize,
    /// The most records to read.
    max_records: usize,
    /// The last place `line` counted to and the newlines before it, so errors met one after
    /// another while skipping bad header records count each byte once.
    counted: Cell<(usize, usize)>,
    // Depth and part limits have historically been Syntax errors. Never recover them.
    limit_hit: bool,
}

/// Why a text was refused. Its message is the one `parse` returned as a string before it had
/// a type; `String::from` gives it back for callers that collect messages.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The text is longer than the limit ([`MAX_BYTES`] unless the caller raised it).
    #[error("STEP file too large ({} MB, limit {} MB)", .bytes >> 20, .limit >> 20)]
    TooLarge {
        /// The text's length.
        bytes: usize,
        /// The limit it is longer than, in bytes.
        limit: usize,
    },
    /// The text does not start with `ISO-10303-21;`.
    #[error("not a STEP file (no ISO-10303-21 header)")]
    NotStep,
    /// The text ends before `END-ISO-10303-21;`.
    #[error("STEP file ends without END-ISO-10303-21")]
    MissingEnd,
    /// More entity instances than the limit.
    #[error("STEP file has more than {limit} entities")]
    TooManyEntities {
        /// The limit, [`MAX_ENTITIES`].
        limit: usize,
    },
    /// More records than the limit.
    #[error("STEP file has more than {limit} records")]
    TooManyRecords {
        /// The limit, [`MAX_RECORDS`].
        limit: usize,
    },
    /// More parameters than the limit.
    #[error("STEP file has more than {limit} parameters")]
    TooManyParams {
        /// The limit, [`MAX_PARAMS`].
        limit: usize,
    },
    /// Reading the text would take more memory than the caller can spare.
    #[error(
        "STEP file needs about {} MB of memory to read, more than the {} MB available for it",
        .needed >> 20,
        .available >> 20
    )]
    NeedsMemory {
        /// The memory reading it would take, [`PEAK_PER_BYTE`] times the text's length.
        needed: usize,
        /// The memory the caller can spare, in bytes.
        available: usize,
    },
    /// The [`Progress`] watcher cancelled.
    #[error("STEP import cancelled")]
    Cancelled,
    /// The text breaks the exchange structure's syntax.
    #[error("STEP syntax error at line {line}: {message}")]
    Syntax {
        /// The line, counted from 1.
        line: usize,
        /// What was wrong.
        message: String,
    },
}

impl From<Error> for String {
    fn from(e: Error) -> String {
        e.to_string()
    }
}

impl Lexer<'_> {
    fn line(&self) -> usize {
        let (at, before) = self.counted.get();
        let (from, before) = if self.i >= at { (at, before) } else { (0, 0) };
        let Some(b) = self.s.get(from..self.i) else {
            return 0;
        };
        #[allow(clippy::naive_bytecount)] // no bytecount dependency in the record
        let newlines = before + b.iter().filter(|c| **c == b'\n').count();
        self.counted.set((self.i, newlines));
        newlines + 1
    }
    /// Where the next line after `from` that starts with a keyword begins.
    fn next_header_line(&self, from: usize) -> Option<usize> {
        let rest = self.s.get(from..)?;
        let mut at = rest.iter().position(|&c| c == b'\n')? + 1;
        loop {
            let line = at
                + rest
                    .get(at..)?
                    .iter()
                    .take_while(|c| matches!(c, b' ' | b'\t' | b'\r'))
                    .count();
            if rest.get(line)?.is_ascii_uppercase() {
                return Some(from + line);
            }
            at += rest.get(at..)?.iter().position(|&c| c == b'\n')? + 1;
        }
    }
    fn fail<T>(&self, msg: &str) -> Result<T, Error> {
        Err(Error::Syntax {
            line: self.line(),
            message: msg.to_string(),
        })
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn at_cut(&self) -> bool {
        self.mode == Mode::AllowEarlyEnd && self.i == self.s.len()
    }
    // Use this only where more text could supply the missing token. A bad token can
    // also consume the last byte, so a syntax error at the end is not enough.
    fn expected<T>(&self, msg: &str) -> Result<T, Error> {
        if self.at_cut() {
            Err(Error::MissingEnd)
        } else {
            self.fail(msg)
        }
    }
    /// Skip whitespace and comments.
    fn ws(&mut self) -> Result<(), Error> {
        loop {
            match self.peek() {
                Some(c) if c.is_ascii_whitespace() => self.i += 1,
                Some(b'/') if self.s.get(self.i + 1) == Some(&b'*') => {
                    let rest = self.s.get(self.i + 2..).unwrap_or(&[]);
                    match rest.windows(2).position(|w| w == b"*/") {
                        Some(p) => self.i += p + 4,
                        None if self.mode == Mode::AllowEarlyEnd => {
                            self.i = self.s.len();
                            return Err(Error::MissingEnd);
                        }
                        None => return self.fail("unterminated comment"),
                    }
                }
                // The first byte of a comment can be the last byte of a download.
                Some(b'/') if self.mode == Mode::AllowEarlyEnd && self.i + 1 == self.s.len() => {
                    self.i += 1;
                    return Err(Error::MissingEnd);
                }
                _ => return Ok(()),
            }
        }
    }
    fn eat(&mut self, c: u8) -> Result<bool, Error> {
        self.ws()?;
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn expect(&mut self, c: u8) -> Result<(), Error> {
        if self.eat(c)? {
            Ok(())
        } else {
            self.expected(&format!("expected `{}`", c as char))
        }
    }
    /// Skip an optional metadata section without interpreting its contents.
    /// A terminator inside a string, comment or resource identifier is data.
    fn skip_section(&mut self) -> Result<(), Error> {
        loop {
            self.ws()?;
            let Some(c) = self.peek() else {
                return self.expected("unterminated section");
            };
            match c {
                b'\'' | b'"' | b'<' => {
                    let end = if c == b'<' { b'>' } else { c };
                    self.i += 1;
                    loop {
                        let Some(next) = self.peek() else {
                            return self.expected("unterminated section");
                        };
                        self.i += 1;
                        if next == end {
                            if c == b'\'' && self.peek() == Some(end) {
                                self.i += 1;
                            } else {
                                break;
                            }
                        }
                    }
                }
                c if c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'!') => {
                    let start = self.i;
                    while self.peek().is_some_and(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'!')
                    }) {
                        self.i += 1;
                    }
                    if self
                        .s
                        .get(start..self.i)
                        .is_some_and(|word| word.eq_ignore_ascii_case(b"ENDSEC"))
                        && self.eat(b';')?
                    {
                        return Ok(());
                    }
                }
                _ => self.i += 1,
            }
        }
    }

    fn keyword(&mut self) -> Result<String, Error> {
        self.ws()?;
        let st = self.i;
        if self.peek() == Some(b'!') {
            self.i += 1;
        }
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == b'_' || c == b'-' {
                self.i += 1;
            } else {
                break;
            }
        }
        if self.i == st {
            return self.expected("expected a keyword");
        }
        Ok(String::from_utf8_lossy(self.s.get(st..self.i).unwrap_or(&[])).to_ascii_uppercase())
    }
    fn number(&mut self) -> Result<Param, Error> {
        let st = self.i;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.' | b'E' | b'e') {
                self.i += 1;
            } else {
                break;
            }
        }
        let t = std::str::from_utf8(self.s.get(st..self.i).unwrap_or(&[])).unwrap_or("");
        // Even digits beyond i64 can still take a decimal point. Only a delimiter
        // commits them to an integer. A sign alone can still take its first digit.
        if self.at_cut() {
            let unsigned = t.strip_prefix(['+', '-']).unwrap_or(t);
            let exponent = t.split_once(['E', 'e']);
            if unsigned == "."
                || unsigned.bytes().all(|c| c.is_ascii_digit())
                || matches!(exponent, Some((m, "" | "+" | "-")) if m.parse::<f64>().is_ok())
            {
                return Err(Error::MissingEnd);
            }
        }
        // Part 21 numbers start with a digit after the sign; a lone `.` or `+.` (or `-.E3`)
        // would otherwise become 0.0 through the `1.` fix-up below.
        let mantissa = t.split(['E', 'e']).next().unwrap_or("");
        if !mantissa.bytes().any(|c| c.is_ascii_digit()) {
            return self.fail(&format!("bad number `{t}`"));
        }
        if !t.contains(['.', 'E', 'e']) {
            return match t.parse::<i64>() {
                Ok(i) => Ok(Param::Int(i)),
                // An integer is a count or an index: one beyond i64 is refused, not rounded
                // into a real.
                Err(e)
                    if matches!(
                        e.kind(),
                        IntErrorKind::PosOverflow | IntErrorKind::NegOverflow
                    ) =>
                {
                    self.fail(&format!("integer `{t}` out of range"))
                }
                Err(_) => self.fail(&format!("bad number `{t}`")),
            };
        }
        // STEP allows `1.` and `1.E-3`.
        let fixed = t.replace(".E", ".0E").replace(".e", ".0e");
        let fixed = if fixed.ends_with('.') {
            format!("{fixed}0")
        } else {
            fixed
        };
        match fixed.parse::<f64>() {
            Ok(x) => Ok(Param::Real(x)),
            Err(_) => self.fail(&format!("bad number `{t}`")),
        }
    }
    fn string(&mut self) -> Result<String, Error> {
        // Opening quote consumed by the caller.
        let mut raw = Vec::new();
        loop {
            match self.peek() {
                None => return self.expected("unterminated string"),
                Some(b'\'') if self.s.get(self.i + 1) == Some(&b'\'') => {
                    raw.push(b'\'');
                    self.i += 2;
                }
                // A lone quote ends the string only where a string can end: before `,` or `)`
                // (after blanks and comments) or at the end of the input. Anywhere else it is an
                // apostrophe the writer did not double (`'Brut d'usinage'`, #21177), kept as
                // text. A well-formed file never has a lone quote there, so it reads the same.
                Some(b'\'') if !self.string_may_end_at(self.i + 1) => {
                    raw.push(b'\'');
                    self.i += 1;
                }
                Some(b'\'') => {
                    self.i += 1;
                    break;
                }
                Some(b'\n' | b'\r') => self.i += 1,
                Some(c) => {
                    raw.push(c);
                    self.i += 1;
                }
            }
        }
        Ok(decode_string(&raw))
    }
    /// Whether the next byte at or after `j`, past blanks and `/* */` comments, can follow a
    /// string: `,`, `)` or the end of the input. Reads ahead without moving.
    fn string_may_end_at(&self, mut j: usize) -> bool {
        loop {
            match self.s.get(j) {
                None | Some(b',' | b')') => return true,
                Some(c) if c.is_ascii_whitespace() => j += 1,
                Some(b'/') if self.s.get(j + 1) == Some(&b'*') => {
                    let rest = self.s.get(j + 2..).unwrap_or(&[]);
                    match rest.windows(2).position(|w| w == b"*/") {
                        Some(p) => j += p + 4,
                        None => return true,
                    }
                }
                Some(_) => return false,
            }
        }
    }
    fn count_param(&mut self) -> Result<(), Error> {
        if self.params >= self.max_params {
            return Err(Error::TooManyParams {
                limit: self.max_params,
            });
        }
        self.params += 1;
        Ok(())
    }
    fn param(&mut self, depth: usize) -> Result<Param, Error> {
        if depth > MAX_DEPTH {
            self.limit_hit = true;
            return self.fail("parameters nested too deeply");
        }
        self.count_param()?;
        self.ws()?;
        let Some(c) = self.peek() else {
            return self.expected("unexpected end of file");
        };
        match c {
            b'$' => {
                self.i += 1;
                Ok(Param::Null)
            }
            b'*' => {
                self.i += 1;
                Ok(Param::Derived)
            }
            b'\'' => {
                self.i += 1;
                Ok(Param::Str(self.string()?))
            }
            b'"' => {
                self.i += 1;
                let st = self.i;
                while self.peek().is_some_and(|c| c != b'"') {
                    self.i += 1;
                }
                if self.at_cut() {
                    // A binary value starts with the unused bit count and continues
                    // in hex. A terminator or another assignment cannot be part of it.
                    let bits = self.s.get(st..).unwrap_or_default();
                    if let Some((&unused, digits)) = bits.split_first()
                        && (!(b'0'..=b'3').contains(&unused)
                            || !digits.iter().all(u8::is_ascii_hexdigit))
                    {
                        return self.fail("invalid unterminated binary value");
                    }
                    return Err(Error::MissingEnd);
                }
                let v = String::from_utf8_lossy(self.s.get(st..self.i).unwrap_or(&[])).to_string();
                self.expect(b'"')?;
                Ok(Param::Binary(v))
            }
            b'#' => {
                self.i += 1;
                let st = self.i;
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.i += 1;
                }
                let t = std::str::from_utf8(self.s.get(st..self.i).unwrap_or(&[])).unwrap_or("");
                if t.is_empty() && self.at_cut() {
                    return Err(Error::MissingEnd);
                }
                t.parse::<u64>()
                    .map(Param::Ref)
                    .or_else(|_| self.fail("bad entity reference"))
            }
            b'.' if self
                .s
                .get(self.i + 1)
                .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_') =>
            {
                self.i += 1;
                let st = self.i;
                while self.peek().is_some_and(|c| c != b'.') {
                    self.i += 1;
                }
                let name = String::from_utf8_lossy(self.s.get(st..self.i).unwrap_or_default());
                let name = name.trim();
                // Blanks can precede the closing dot. A separator inside the name
                // can mean the scan has already crossed into another record.
                if self.mode == Mode::AllowEarlyEnd
                    && !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    return self.fail("invalid enumeration name");
                }
                self.expect(b'.')?;
                Ok(Param::Enum(name.to_ascii_uppercase()))
            }
            b'(' => {
                self.i += 1;
                Ok(Param::List(self.list_rest(depth + 1)?))
            }
            c if c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.') => self.number(),
            c if c.is_ascii_alphabetic() || c == b'!' => {
                let name = self.keyword()?;
                self.expect(b'(')?;
                Ok(Param::Typed(name, self.list_rest(depth + 1)?))
            }
            _ => self.fail(&format!("unexpected `{}`", c as char)),
        }
    }
    /// Parameters after an opening `(` up to and including the `)`.
    fn list_rest(&mut self, depth: usize) -> Result<Vec<Param>, Error> {
        let mut v = Vec::new();
        if self.eat(b')')? {
            return Ok(v);
        }
        // An empty list could still close, even at the depth or parameter limit.
        if self.at_cut() {
            return Err(Error::MissingEnd);
        }
        loop {
            v.push(self.param(depth)?);
            if self.eat(b',')? {
                continue;
            }
            self.expect(b')')?;
            return Ok(v);
        }
    }
    fn instance(&mut self) -> Result<Vec<Record>, Error> {
        let records = if self.eat(b'(')? {
            let mut rs = Vec::new();
            while !self.eat(b')')? {
                if !rs.is_empty() && self.at_cut() {
                    return Err(Error::MissingEnd);
                }
                if rs.len() > MAX_COMPLEX_PARTS {
                    self.limit_hit = true;
                    return self.fail("complex entity with too many parts");
                }
                rs.push(self.record()?);
            }
            if rs.is_empty() && self.mode == Mode::AllowEarlyEnd {
                return self.fail("empty complex entity");
            }
            rs
        } else {
            vec![self.record()?]
        };
        self.expect(b';')?;
        Ok(records)
    }

    /// Check just the damaged instance. A permissive token (especially an enumeration)
    /// may have consumed a terminator before the parser noticed the error. Never jump
    /// over that terminator, another assignment or a section boundary.
    fn resume_after(&mut self, start: usize) -> bool {
        let failed_at = self.i;
        self.i = start;
        let mut depth = 0_usize;
        let mut closed = false;
        loop {
            if self.ws().is_err() {
                return false;
            }
            match self.peek() {
                None | Some(b'=' | b'<' | b'>') => return false,
                Some(b';') => return closed && self.i >= failed_at && self.next_instance(),
                _ if closed => return false,
                Some(b'(') => {
                    // One extra pair encloses the parts of a complex instance.
                    if depth > MAX_DEPTH {
                        return false;
                    }
                    depth += 1;
                    self.i += 1;
                }
                Some(b')') => {
                    let Some(rest) = depth.checked_sub(1) else {
                        return false;
                    };
                    depth = rest;
                    closed = depth == 0;
                    self.i += 1;
                }
                Some(quote @ (b'\'' | b'"')) => {
                    self.i += 1;
                    loop {
                        let Some(c) = self.peek() else { return false };
                        self.i += 1;
                        if c == quote {
                            if quote == b'\'' && self.peek() == Some(quote) {
                                self.i += 1;
                            } else if quote == b'\'' && !self.string_may_end_at(self.i) {
                                // A stray apostrophe or a broken delimiter is ambiguous.
                                return false;
                            } else {
                                break;
                            }
                        }
                    }
                }
                _ => self.i += 1,
            }
        }
    }

    fn next_instance(&mut self) -> bool {
        self.i += 1;
        let after = self.i;
        if self.ws().is_err() {
            return false;
        }
        // The normal DATA loop checks the full #digits= prefix and ENDSEC;.
        // Never search beyond another token, even on a line that looks broken.
        // A comment may stand before the instance on its line, so any line end in between counts.
        self.peek() != Some(b'#')
            || self
                .s
                .get(after..self.i)
                .is_some_and(|gap| gap.contains(&b'\n'))
    }

    fn record(&mut self) -> Result<Record, Error> {
        if self.records >= self.max_records {
            return Err(Error::TooManyRecords {
                limit: self.max_records,
            });
        }
        self.records += 1;
        let name = long_name(self.keyword()?);
        self.expect(b'(')?;
        let params = if name == "FILL_AREA_STYLE" && self.eat(b',')? {
            // KOMPAS-3D can leave the name blank before the fill styles aggregate.
            self.count_param()?;
            self.ws()?;
            if self.peek() != Some(b'(') {
                return self.expected("expected fill styles list");
            }
            let styles = self.param(1)?;
            self.expect(b')')?;
            vec![Param::Str(String::new()), styles]
        } else {
            self.list_rest(1)?
        };
        Ok(Record { name, params })
    }
}

/// An entity name as its long form where it is a short name of ISO's short-names file
/// ([`SHORT_NAMES`]). `step-import`'s table (#2582) mapped `CMCRSG` to `COMPOSITE_CURVE`; it is
/// `COMPOSITE_CURVE_SEGMENT`, and `COMPOSITE_CURVE` is `CMPCRV`.
fn long_name(name: String) -> String {
    match SHORT_NAMES.binary_search_by(|(short, _)| (*short).cmp(name.as_str())) {
        Ok(i) => SHORT_NAMES
            .get(i)
            .map_or(name, |(_, long)| (*long).to_string()),
        Err(_) => name,
    }
}

/// Decode the Part 21 string escapes (`\X\hh`, `\X2\…\X0\`, `\X4\…\X0\`, `\S\c`, `\\`).
fn decode_string(raw: &[u8]) -> String {
    decode_string_with(raw, |rest| rest.windows(4).position(|w| w == b"\\X0\\"))
}

/// [`decode_string`] with the search for a run's `\X0\` given, so a test can count its steps.
/// `find_end(rest)` is the offset of the first `\X0\` in `rest`.
///
/// A `\X2\` or `\X4\` with no `\X0\` after it is kept as written. The search for the
/// terminator is remembered: the first `\X0\` at or after one position is also the first at or
/// after every later position up to it, and when none follows one position none follows any
/// later one. So a search starts only past the terminator the last one found, the searches
/// cover disjoint stretches of `raw`, and decoding is linear however many unterminated runs the
/// string holds (searching again from each one made it quadratic).
fn decode_string_with(raw: &[u8], mut find_end: impl FnMut(&[u8]) -> Option<usize>) -> String {
    let mut out = String::new();
    let mut i = 0;
    // The last search's answer: the position in `raw` of the first `\X0\` it found (`None`:
    // none to the end). `None` outside: no search yet.
    let mut next_end: Option<Option<usize>> = None;
    let hex = |b: &[u8]| {
        std::str::from_utf8(b)
            .ok()
            .and_then(|t| u32::from_str_radix(t, 16).ok())
    };
    while let Some(&c) = raw.get(i) {
        if c == b'\\' {
            let rest = raw.get(i..).unwrap_or(&[]);
            if rest.starts_with(b"\\\\") {
                out.push('\\');
                i += 2;
                continue;
            }
            if rest.starts_with(b"\\X\\")
                && let Some(v) = rest.get(3..5).and_then(hex)
            {
                out.push(char::from_u32(v).unwrap_or('?'));
                i += 5;
                continue;
            }
            let mut run = false;
            for (tag, width) in [(&b"\\X2\\"[..], 4usize), (&b"\\X4\\"[..], 8)] {
                if !rest.starts_with(tag) {
                    continue;
                }
                let found = match next_end {
                    Some(Some(end)) if end >= i => Some(end),
                    Some(None) => None,
                    _ => {
                        let found = find_end(rest).map(|end| i + end);
                        next_end = Some(found);
                        found
                    }
                };
                if let Some(end) = found.and_then(|end| end.checked_sub(i)) {
                    let body = rest.get(4..end).unwrap_or(&[]);
                    let units: Vec<u32> = body.chunks(width).filter_map(hex).collect();
                    if width == 4 {
                        let u16s: Vec<u16> = units.iter().map(|u| *u as u16).collect();
                        out.push_str(&String::from_utf16_lossy(&u16s));
                    } else {
                        out.extend(units.iter().map(|u| char::from_u32(*u).unwrap_or('?')));
                    }
                    i += end + 4;
                    run = true;
                    break;
                }
            }
            // A run may be followed straight away by the backslash of the next escape
            // (SolidCraft #2344).
            if run {
                continue;
            }
            // `\S\` takes a basic-alphabet character (space to `~`); before any other byte,
            // the start of a UTF-8 character, adding 128 would split it into mojibake, so the
            // escape is kept as written.
            if rest.starts_with(b"\\S\\")
                && let Some(&ch) = rest.get(3)
                && (b' '..=b'~').contains(&ch)
            {
                out.push(char::from_u32(u32::from(ch) + 128).unwrap_or('?'));
                i += 4;
                continue;
            }
            out.push('\\');
            i += 1;
            continue;
        }
        // Plain bytes: keep UTF-8 runs intact.
        let st = i;
        while raw.get(i).is_some_and(|c| *c != b'\\') {
            i += 1;
        }
        out.push_str(&String::from_utf8_lossy(raw.get(st..i).unwrap_or(&[])));
    }
    out
}

/// Someone waiting for a long parse: told how far it is, and able to stop it.
pub trait Progress {
    /// Stop at the next check.
    fn cancelled(&self) -> bool;
    /// `done` of `total` bytes read.
    fn progress(&self, stage: &'static str, done: usize, total: usize);
}

/// Parse an exchange structure.
pub fn parse(text: &str) -> Result<Exchange, Error> {
    parse_with(text, None)
}

/// [`parse`], reporting progress to `watch` and stopping when it cancels.
pub fn parse_with(text: &str, watch: Option<&dyn Progress>) -> Result<Exchange, Error> {
    parse_limited(text, watch, LIMITS)
}

/// [`parse_with`] for compact numeric aggregates, such as IFC coordinate and index lists.
/// Allows one parameter per two text bytes instead of four, without raising [`MAX_PARAMS`],
/// the other absolute limits or the nesting limit. The memory estimate is doubled.
pub fn parse_compact_with(text: &str, watch: Option<&dyn Progress>) -> Result<Exchange, Error> {
    parse_limited(
        text,
        watch,
        Limits {
            bytes_per_param: 2,
            ..LIMITS
        },
    )
}

/// [`parse_with`] reading a text of up to `max_bytes` (never less than [`MAX_BYTES`]); the
/// entity, record and parameter limits grow in proportion. For a caller whose user raised the
/// largest file to open (#13329).
pub fn parse_with_max_bytes(
    text: &str,
    watch: Option<&dyn Progress>,
    max_bytes: usize,
) -> Result<Exchange, Error> {
    parse_limited(text, watch, Limits::for_bytes(max_bytes))
}

/// [`parse_with_max_bytes`] refusing, before it reads anything, a text whose reading would take
/// more than `memory` bytes ([`PEAK_PER_BYTE`] times its length): [`Error::NeedsMemory`]. For a
/// caller that knows what the machine can spare, so a large file opens on a machine that can
/// hold it and is refused by name on one that can't.
pub fn parse_with_budget(
    text: &str,
    watch: Option<&dyn Progress>,
    max_bytes: usize,
    memory: usize,
) -> Result<Exchange, Error> {
    let limits = Limits {
        memory,
        ..Limits::for_bytes(max_bytes)
    };
    parse_limited(text, watch, limits)
}

/// A DATA instance left out of the exchange.
#[derive(Debug, PartialEq, Eq)]
pub struct Unreadable {
    /// One-based line where the parser found the error.
    pub line: usize,
    /// The instance number after the hash sign.
    pub record: u64,
    /// Parser diagnostic, limited to its first 160 characters.
    pub reason: String,
}

/// Omissions in source order. References to omitted ids remain unresolved.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Recovery {
    /// The first 100 omissions at most.
    pub unreadable: Vec<Unreadable>,
    /// All omitted instances, including those beyond the list.
    pub unreadable_total: usize,
}

/// Like [`parse_with_budget`], but allow damaged, balanced, semicolon-terminated DATA instances
/// before a fresh instance on another line or the section end. Refuse ambiguous ids,
/// missing closing sections, or losses above 1% of instances or 1,000 instances.
/// The caller must check the report before using the possibly incomplete exchange.
pub fn parse_recovering(
    text: &str,
    watch: Option<&dyn Progress>,
    max_bytes: usize,
    memory: usize,
) -> Result<(Exchange, Recovery), Error> {
    read_exchange(
        text,
        watch,
        Limits {
            memory,
            ..Limits::for_bytes(max_bytes)
        },
        Mode::Recover,
        None,
    )
    .map(|read| (read.exchange, read.recovery))
}

/// Where a STEP text stopped before its closing keyword and semicolon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EarlyEnd {
    /// One-based line at the end of the supplied text.
    pub line: usize,
    /// The unfinished DATA instance, if its full `#id=` was read.
    pub record: Option<u64>,
}

/// Like [`parse_with_budget`], but also accept a text cut off after at least one
/// complete DATA instance. The second result is `None` for a complete file.
/// A partial instance contributes no records. References to it stay unresolved.
/// Unlike [`parse_recovering`], this never skips a malformed DATA instance.
/// The caller must check the report before using the exchange.
pub fn parse_with_early_end(
    text: &str,
    watch: Option<&dyn Progress>,
    max_bytes: usize,
    memory: usize,
) -> Result<(Exchange, Option<EarlyEnd>), Error> {
    read_exchange(
        text,
        watch,
        Limits {
            memory,
            ..Limits::for_bytes(max_bytes)
        },
        Mode::AllowEarlyEnd,
        None,
    )
    .map(|read| (read.exchange, read.ends_early))
}

/// Whether reading a STEP text of `len` bytes fits in `memory` bytes: [`Error::NeedsMemory`],
/// naming [`PEAK_PER_BYTE`] times `len`, when it doesn't. A caller can ask this before it reads
/// the file, to warn that it may need more memory than there is.
pub fn check_memory(len: usize, memory: usize) -> Result<(), Error> {
    check_memory_at(len, memory, PEAK_PER_BYTE)
}

fn check_memory_at(len: usize, memory: usize, peak_per_byte: usize) -> Result<(), Error> {
    let needed = len.saturating_mul(peak_per_byte);
    if needed > memory {
        return Err(Error::NeedsMemory {
            needed,
            available: memory,
        });
    }
    Ok(())
}

/// [`parse_with`] with the counts it refuses beyond given.
fn parse_limited(
    text: &str,
    watch: Option<&dyn Progress>,
    limits: Limits,
) -> Result<Exchange, Error> {
    read_exchange(text, watch, limits, Mode::Strict, None).map(|read| read.exchange)
}

/// As [`parse_with_max_bytes`], charging each DATA instance to a budget shared
/// across documents. An unreadable member still spends the instances read up
/// to the error. The usual per-file limits apply independently.
pub fn parse_counted(
    text: &str,
    watch: Option<&dyn Progress>,
    max_bytes: usize,
    remaining: &mut usize,
) -> Result<Exchange, Error> {
    read_exchange(
        text,
        watch,
        Limits::for_bytes(max_bytes),
        Mode::Strict,
        Some(remaining),
    )
    .map(|read| read.exchange)
}

#[derive(Debug)]
struct Parsed {
    exchange: Exchange,
    recovery: Recovery,
    ends_early: Option<EarlyEnd>,
}

fn read_exchange(
    text: &str,
    watch: Option<&dyn Progress>,
    limits: Limits,
    mode: Mode,
    remaining: Option<&mut usize>,
) -> Result<Parsed, Error> {
    // Before the byte order mark is stripped, so a marked file still counts those bytes.
    let source_bytes = text.len();
    if source_bytes > limits.bytes {
        return Err(Error::TooLarge {
            bytes: source_bytes,
            limit: limits.bytes,
        });
    }
    let peak_per_byte = PEAK_PER_BYTE * (BYTES_PER_PARAM / limits.bytes_per_param);
    check_memory_at(source_bytes, limits.memory, peak_per_byte)?;
    let limits = limits.for_text(source_bytes);
    // Some writers start the file with a UTF-8 byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lx = Lexer {
        s: text.as_bytes(),
        i: 0,
        mode,
        pending: None,
        params: 0,
        max_params: limits.params,
        records: 0,
        max_records: limits.records,
        counted: Cell::new((0, 0)),
        limit_hit: false,
    };
    let magic = lx.keyword()?;
    if magic != "ISO-10303-21" {
        return Err(Error::NotStep);
    }
    lx.expect(b';')?;
    let mut ex = Exchange {
        source_bytes,
        ..Exchange::default()
    };
    match read_sections(&mut lx, &mut ex, watch, limits, remaining) {
        Ok(recovery) => Ok(Parsed {
            exchange: ex,
            recovery,
            ends_early: None,
        }),
        Err(Error::MissingEnd) if lx.at_cut() && !ex.entities.is_empty() => {
            if watch.is_some_and(Progress::cancelled) {
                return Err(Error::Cancelled);
            }
            Ok(Parsed {
                exchange: ex,
                recovery: Recovery::default(),
                ends_early: Some(EarlyEnd {
                    line: lx.line(),
                    record: lx.pending,
                }),
            })
        }
        Err(error) => Err(error),
    }
}

fn read_sections(
    lx: &mut Lexer<'_>,
    ex: &mut Exchange,
    watch: Option<&dyn Progress>,
    limits: Limits,
    mut remaining: Option<&mut usize>,
) -> Result<Recovery, Error> {
    let mut skipped = BTreeSet::new();
    let mut unreadable = Vec::new();
    loop {
        lx.ws()?;
        if lx.peek().is_none() {
            return Err(Error::MissingEnd);
        }
        let kw = lx.keyword()?;
        match kw.as_str() {
            "HEADER" => {
                lx.expect(b';')?;
                loop {
                    // The header only describes the file, and other CAD systems read past a
                    // record that does not parse (#11650): skip to the next line that starts
                    // with a keyword. If there is none, the file is not readable.
                    let start = lx.i;
                    // A header without its `ENDSEC;` must not read the DATA section as
                    // header records to skip.
                    if lx.keyword().as_deref() == Ok("DATA") {
                        return lx.fail("expected `ENDSEC;` before `DATA`");
                    }
                    lx.i = start;
                    let record = (|| {
                        let k = lx.keyword()?;
                        if k == "ENDSEC" {
                            lx.expect(b';')?;
                            return Ok(None);
                        }
                        lx.expect(b'(')?;
                        let params = lx.list_rest(1)?;
                        lx.expect(b';')?;
                        Ok(Some((k, params)))
                    })();
                    let (k, params) = match record {
                        Ok(Some(record)) => record,
                        Ok(None) => break,
                        Err(e) => {
                            let Some(next) = lx.next_header_line(start) else {
                                return Err(e);
                            };
                            lx.i = next;
                            continue;
                        }
                    };
                    match k.as_str() {
                        "FILE_SCHEMA" => {
                            if let Some(Param::List(v)) = params.first() {
                                ex.schemas = v
                                    .iter()
                                    .filter_map(|p| p.as_str().map(str::to_string))
                                    .collect();
                            }
                        }
                        "FILE_DESCRIPTION" => {
                            if let Some(Param::List(v)) = params.first() {
                                ex.description = v
                                    .iter()
                                    .filter_map(|p| p.as_str())
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                ex.header.descriptions = v
                                    .iter()
                                    .filter_map(|p| p.as_str().map(str::to_string))
                                    .collect();
                            }
                            if let Some(level) = params.get(1).and_then(Param::as_str) {
                                level.clone_into(&mut ex.header.implementation_level);
                            }
                        }
                        "FILE_NAME" => {
                            let string = |i: usize| {
                                params
                                    .get(i)
                                    .and_then(Param::as_str)
                                    .unwrap_or("")
                                    .to_string()
                            };
                            let strings = |i: usize| -> Vec<String> {
                                params
                                    .get(i)
                                    .and_then(Param::as_list)
                                    .unwrap_or(&[])
                                    .iter()
                                    .filter_map(|p| p.as_str().map(str::to_string))
                                    .collect()
                            };
                            ex.header.file_name = string(0);
                            ex.header.time_stamp = string(1);
                            ex.header.authors = strings(2);
                            ex.header.organizations = strings(3);
                            ex.header.preprocessor_version = string(4);
                            ex.header.originating_system = string(5);
                            ex.header.authorization = string(6);
                            ex.preprocessor = params
                                .get(4)
                                .and_then(Param::as_str)
                                .unwrap_or("")
                                .to_string();
                            ex.originating_system = params
                                .get(5)
                                .and_then(Param::as_str)
                                .unwrap_or("")
                                .to_string();
                        }
                        _ => {}
                    }
                }
            }
            "DATA" => {
                // Optional `DATA('name', ('schema'));`
                if lx.eat(b'(')? {
                    lx.list_rest(1)?;
                }
                lx.expect(b';')?;
                loop {
                    lx.ws()?;
                    if lx.peek() != Some(b'#') {
                        let k = lx.keyword()?;
                        if k == "ENDSEC" {
                            lx.expect(b';')?;
                            break;
                        }
                        if lx.at_cut() && "ENDSEC".starts_with(&k) {
                            return Err(Error::MissingEnd);
                        }
                        return lx.fail(&format!("unexpected `{k}` in DATA"));
                    }
                    let instances = ex.entities.len() + ex.duplicates.len() + skipped.len();
                    // A partial assignment must fit the entity budget too. The other
                    // modes keep their original error order below.
                    if lx.mode == Mode::AllowEarlyEnd && instances >= limits.entities {
                        return Err(Error::TooManyEntities {
                            limit: limits.entities,
                        });
                    }
                    lx.i += 1;
                    let st = lx.i;
                    while lx.peek().is_some_and(|c| c.is_ascii_digit()) {
                        lx.i += 1;
                    }
                    let id: u64 = match std::str::from_utf8(lx.s.get(st..lx.i).unwrap_or(&[]))
                        .ok()
                        .and_then(|t| t.parse().ok())
                    {
                        Some(id) => id,
                        None if lx.i == st && lx.at_cut() => return Err(Error::MissingEnd),
                        None => return lx.fail("bad entity id"),
                    };
                    lx.expect(b'=')?;
                    lx.pending = Some(id);
                    if let Some(left) = remaining.as_deref_mut() {
                        *left = left
                            .checked_sub(1)
                            .ok_or(Error::TooManyEntities { limit: instances })?;
                    }
                    let start = lx.i;
                    // One hit in a skipped header record says nothing about this instance.
                    lx.limit_hit = false;
                    let records = match lx.instance() {
                        Ok(records) => Some(records),
                        Err(Error::Syntax { line, message })
                            if lx.mode == Mode::Recover && !lx.limit_hit =>
                        {
                            if skipped.len() >= 1_000
                                || ex.entities.contains_key(&id)
                                || !skipped.insert(id)
                                || !lx.resume_after(start)
                            {
                                return Err(Error::Syntax { line, message });
                            }
                            if unreadable.len() < 100 {
                                // A malformed number can itself be megabytes long.
                                let reason = message.chars().take(160).collect();
                                unreadable.push(Unreadable {
                                    line,
                                    record: id,
                                    reason,
                                });
                            }
                            None
                        }
                        Err(error) => return Err(error),
                    };
                    lx.pending = None;
                    // A duplicate's records were read too, so it counts as an instance.
                    if instances.is_multiple_of(4096)
                        && let Some(w) = watch
                    {
                        if w.cancelled() {
                            return Err(Error::Cancelled);
                        }
                        w.progress("reading", lx.i, lx.s.len());
                    }
                    if instances >= limits.entities {
                        return Err(Error::TooManyEntities {
                            limit: limits.entities,
                        });
                    }
                    let Some(records) = records else { continue };
                    if skipped.contains(&id) {
                        return lx.fail("a skipped entity id is defined again");
                    }
                    // A duplicate id is invalid; some writers emit them for geometry nobody
                    // reads. Keep the first definition and report it.
                    match ex.entities.entry(id) {
                        Entry::Occupied(_) => ex.duplicates.push(id),
                        Entry::Vacant(v) => {
                            v.insert(Entity { records });
                        }
                    }
                }
            }
            "END-ISO-10303-21" => {
                lx.expect(b';')?;
                let unreadable_total = skipped.len();
                let instances = ex.entities.len() + ex.duplicates.len() + unreadable_total;
                if unreadable_total > instances / 100 {
                    return lx.fail("more than one percent of DATA instances are unreadable");
                }
                return Ok(Recovery {
                    unreadable,
                    unreadable_total,
                });
            }
            // Optional Part 21 edition 3 metadata is skipped, not resolved.
            "ANCHOR" | "REFERENCE" | "SIGNATURE" => lx.skip_section()?,
            _ if lx.at_cut()
                && [
                    "DATA",
                    "ANCHOR",
                    "REFERENCE",
                    "SIGNATURE",
                    "END-ISO-10303-21",
                ]
                .iter()
                .any(|word| word.starts_with(&kw)) =>
            {
                return Err(Error::MissingEnd);
            }
            _ => return lx.fail(&format!("unexpected `{kw}`")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    // Small populations isolate a field or relationship. Use a literal declaration,
    // independent of the writer, and keep the labels and instance numbers stable.
    fn edition_two_file(records: &str) -> String {
        format!("ISO-10303-21;HEADER;
FILE_DESCRIPTION(('size of a bore'),'2;1');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {{ 1 0 10303 442 3 1 4 }}'));
ENDSEC;DATA;
#1=APPLICATION_CONTEXT('mechanical');
#2=APPLICATION_PROTOCOL_DEFINITION('international standard','ap242_managed_model_based_3d_engineering',2020,#1);
#3=PRODUCT_CONTEXT('',#1,'mechanical');
#4=PRODUCT('part','plate','',(#3));
#5=PRODUCT_DEFINITION_FORMATION('A','',#4);
#6=PRODUCT_DEFINITION_CONTEXT('',#1,'design');
#7=PRODUCT_DEFINITION('design','',#5,#6);
#8=PRODUCT_DEFINITION_SHAPE('','',#7);
#9=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#10=SHAPE_ASPECT('bore','',#8,.T.);
{records}
ENDSEC;END-ISO-10303-21;")
    }

    #[test]
    fn edition_two_honours_cancellation_after_parsing() {
        struct Stop;
        impl Progress for Stop {
            fn cancelled(&self) -> bool {
                true
            }
            fn progress(&self, _: &str, _: usize, _: usize) {}
        }
        let file = parse(&edition_two_file("")).unwrap();
        let why = check_edition_two_records(&file, Some(&Stop)).unwrap_err();
        assert!(why.contains("cancelled"), "{why}");
    }

    #[test]
    fn edition_two_checks_the_target_even_when_names_and_counts_match() {
        let good = edition_two_file(
            "#12=PROPERTY_DEFINITION('validation','',#11);
             #11=DIMENSIONAL_SIZE(#10,'diameter');",
        );
        check_edition_two(&good).unwrap();
        for (old, new, instance, attribute) in [
            ("SIZE(#10", "SIZE(#9", "#11 DIMENSIONAL_SIZE", "applies_to"),
            ("'',#11", "'',#9", "#12 PROPERTY_DEFINITION", "definition"),
            ("SIZE(#10", "SIZE(#99", "#11 DIMENSIONAL_SIZE", "applies_to"),
            ("#8,.T.", "#8,.F.", "#11 DIMENSIONAL_SIZE", "WR1"),
        ] {
            let why = check_edition_two(&good.replace(old, new)).unwrap_err();
            assert!(why.contains(instance) && why.contains(attribute), "{why}");
        }
    }

    #[test]
    fn edition_two_size_establishing_a_datum_must_name_itself() {
        let file = edition_two_file(
            "#11=DIMENSIONAL_SIZE_WITH_DATUM_FEATURE('A','',#8,.T.,#11,'diameter');",
        );
        check_edition_two(&file).unwrap();
        let other_aspect = file.replace("#11,'diameter'", "#10,'diameter'");
        let why = check_edition_two(&other_aspect).unwrap_err();
        assert!(
            why.contains("#11") && why.contains("WR1") && why.contains("#10"),
            "{why}"
        );
    }

    #[test]
    fn edition_two_refuses_later_records_and_incomplete_checks() {
        for name in [
            "ANNOTATION_PLACEHOLDER_OCCURRENCE_WITH_LEADER_LINE",
            "V4_UUID_ATTRIBUTE",
        ] {
            let why = check_edition_two(&edition_two_file(&format!("#17={name}();"))).unwrap_err();
            assert!(why.contains("#17") && why.contains(name), "{why}");
        }
        let good = edition_two_file("");
        for bad in [
            good.replace("442 3", "442 4"),
            good.replace("2020", "2022"),
            good.replace("#10=", "#9="),
            good.replace("LENGTH_UNIT()", "V4_UUID_ATTRIBUTE()"),
            good.replace("NAMED_UNIT(*)", "NAMED_UNIT()"),
            good.replace("SI_UNIT(.MILLI.,.METRE.)", "SI_UNIT($,.RADIAN.)"),
            good.replace("PRODUCT_CONTEXT('',#1", "PRODUCT_CONTEXT('',#8"),
            good.replace("(#3)", "(#3,#9)"),
            good.replace("(#3)", "()"),
        ] {
            assert!(check_edition_two(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn edition_two_follows_the_size_value_and_its_limits_through_partial_records() {
        let file = edition_two_file(
            "#11=DIMENSIONAL_SIZE(#10,'diameter');
             #12=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(12.),#9) REPRESENTATION_ITEM('nominal value'));
             #13=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(-0.05),#9) REPRESENTATION_ITEM('lower limit'));
             #14=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(0.10),#9) REPRESENTATION_ITEM('upper limit'));
             #15=TOLERANCE_VALUE(#13,#14);
             #16=PLUS_MINUS_TOLERANCE(#15,#11);
             #17=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#18)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#9)) REPRESENTATION_CONTEXT('',''));
             #18=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.001),#9,'accuracy','');
             #19=SHAPE_DIMENSION_REPRESENTATION('',(#12),#17);
             #20=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#11,#19);",
        );
        check_edition_two(&file).unwrap();
        for (old, new, id) in [
            ("12.),#9", "12.),#10", "#12"),
            ("LENGTH_MEASURE(12.)", "PLANE_ANGLE_MEASURE(12.)", "#12"),
            ("#13,#14", "#13,#9", "#15"),
            ("(#12),#17", "(#9),#17", "#19"),
            ("#11,#19", "#11,#17", "#20"),
        ] {
            let why = check_edition_two(&file.replace(old, new)).unwrap_err();
            assert!(why.contains(id), "{why}");
        }
    }

    #[test]
    fn edition_two_checks_datum_compartments_and_tolerance_modifiers() {
        let file = edition_two_file(
            "#11=DATUM('A','',#8,.F.,'A');
             #12=DATUM_REFERENCE_COMPARTMENT('','',#8,.F.,#11,(SIMPLE_DATUM_REFERENCE_MODIFIER(.MAXIMUM_MATERIAL_REQUIREMENT.)));
             #13=DATUM_SYSTEM('','',#8,.F.,(#12));
             #14=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.02),#9);
             #15=(GEOMETRIC_TOLERANCE('','',#14,#10) GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE((#13))
                  GEOMETRIC_TOLERANCE_WITH_MODIFIERS((.LEAST_MATERIAL_REQUIREMENT.)) POSITION_TOLERANCE());
             #16=TOLERANCE_ZONE_FORM('cylindrical or circular');
             #17=TOLERANCE_ZONE('','',#8,.F.,(#15),#16);
             #18=CIRCULAR_RUNOUT_TOLERANCE('','',#14,#10,(#13));",
        );
        check_edition_two(&file).unwrap();
        for (old, new, id) in [
            ("(#12)", "(#11)", "#13"),
            ("(#15)", "(#14)", "#17"),
            ("#14,#10", "#10,#14", "#15"),
            ("#10,(#13)", "#10,(#11)", "#18"),
            ("POSITION_TOLERANCE()", "POSITION_TOLERANCE(#10)", "#15"),
            ("POSITION_TOLERANCE()", "FLATNESS_TOLERANCE()", "#15"),
        ] {
            let why = check_edition_two(&file.replace(old, new)).unwrap_err();
            assert!(why.contains(id), "{why}");
        }
    }

    #[test]
    fn edition_two_checks_geometry_inside_lists_and_complex_records() {
        let file = edition_two_file(
            "#11=CARTESIAN_POINT('',(0.,0.,0.));
             #12=CARTESIAN_POINT('',(1.,0.,0.));
             #13=(BOUNDED_CURVE() B_SPLINE_CURVE(1,(#11,#12),.UNSPECIFIED.,.F.,.F.)
                  B_SPLINE_CURVE_WITH_KNOTS((2,2),(0.,1.),.UNSPECIFIED.) CURVE()
                  GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_CURVE((1.,1.)) REPRESENTATION_ITEM(''));
             #14=VERTEX_POINT('',#11);
             #15=VERTEX_POINT('',#12);
             #16=EDGE_CURVE('',#14,#15,#13,.T.);
             #17=ORIENTED_EDGE('',*,*,#16,.T.);",
        );
        check_edition_two(&file).unwrap();
        for (old, new, id) in [
            ("#11,#12", "#11,#9", "#13"),
            ("(2,2)", "(2,2.)", "#13"),
            ("#15,#13", "#15,#12", "#16"),
            ("*,*,#16", "$,*,#16", "#17"),
            ("RATIONAL_B_SPLINE_CURVE((1.,1.))", "", "#13"),
        ] {
            let why = check_edition_two(&file.replace(old, new)).unwrap_err();
            assert!(why.contains(id), "{why}");
        }
    }

    #[test]
    fn common_face_names_use_decoded_labels_and_ignore_oriented_wrappers() {
        let ex = parse(
            "ISO-10303-21;DATA;
#1=ADVANCED_FACE('  Inspection \\X2\\00E9\\X0\\  ',(),$,.T.);
#2=FACE_SURFACE('Inspection \\X2\\00E9\\X0\\',(),$,.T.);
#3=FACE('Inspection \\X2\\00E9\\X0\\',());
#4=ORIENTED_FACE('Wrapper',*,#1,.F.);
#5=ORIENTED_FACE('',*,#4,.T.);
#6=ORIENTED_FACE('',*,#5,.T.);
#7=ORIENTED_FACE('',*,#6,.T.);
#8=ORIENTED_FACE('',*,#7,.T.);
ENDSEC;END-ISO-10303-21;",
        )
        .unwrap();
        assert_eq!(
            ex.common_face_name(&[1, 2, 3, 4, 7, 1]),
            Some("Inspection é")
        );
        assert_eq!(
            ex.common_face_name(&[8]),
            None,
            "a fifth oriented wrapper exceeds the bound"
        );
        assert_eq!(
            ex.get(4).unwrap().params()[0].as_str(),
            Some("Wrapper"),
            "source labels are not rewritten"
        );
    }

    #[test]
    fn common_face_names_do_not_guess_missing_mixed_or_invalid_labels() {
        let ex = parse(
            "ISO-10303-21;DATA;
#1=ADVANCED_FACE('Inspection surface',(),$,.T.);
#2=ADVANCED_FACE('Other surface',(),$,.T.);
#3=ADVANCED_FACE('   ',(),$,.T.);
#4=ADVANCED_FACE(' nOnE ',(),$,.T.);
#5=ADVANCED_FACE($,(),$,.T.);
#6=ORIENTED_FACE('',*,#6,.T.);
#7=ORIENTED_FACE('',*,$,.T.);
#8=CARTESIAN_POINT('Inspection surface',(0.,0.,0.));
ENDSEC;END-ISO-10303-21;",
        )
        .unwrap();
        assert_eq!(ex.common_face_name(&[]), None);
        for id in [2, 3, 4, 5, 6, 7, 8, 999] {
            assert_eq!(ex.common_face_name(&[1, id]), None, "face #{id}");
        }
    }

    #[test]
    fn one_entity_budget_spans_sections_and_damaged_members() {
        let mut left = 3;
        let broken = "ISO-10303-21;DATA;#1=A();#2=B(";
        assert!(parse_counted(broken, None, MAX_BYTES, &mut left).is_err());
        assert_eq!(left, 1);
        let next = "ISO-10303-21;DATA;#1=A();ENDSEC;DATA;#2=B();ENDSEC;END-ISO-10303-21;";
        assert!(matches!(
            parse_counted(next, None, MAX_BYTES, &mut left),
            Err(Error::TooManyEntities { limit: 1 })
        ));
        assert_eq!(left, 0);
    }

    #[test]
    fn parses_simple_and_complex() {
        let t = "ISO-10303-21;\nHEADER;FILE_DESCRIPTION((''),'2;1');\nFILE_NAME('a','',(''),(''),'','sys','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;\nDATA;\n#1=CARTESIAN_POINT('p',(0.,1.5E1,-2));\n/* c */ #2=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n#3=X('it''s','\\X2\\00E9\\X0\\',$,#1,LENGTH_MEASURE(1.E-3),\"0F\");\nENDSEC;\nEND-ISO-10303-21;\n";
        let ex = parse(t).unwrap();
        assert_eq!(ex.source_bytes, t.len());
        assert_eq!(ex.schemas, vec!["AUTOMOTIVE_DESIGN"]);
        assert_eq!(ex.originating_system, "sys");
        let p = ex.get(1).unwrap();
        assert_eq!(p.name(), "CARTESIAN_POINT");
        let xyz: Vec<f64> = p.params()[1]
            .as_list()
            .unwrap()
            .iter()
            .filter_map(Param::as_f64)
            .collect();
        assert_eq!(xyz, vec![0.0, 15.0, -2.0]);
        let u = ex.get(2).unwrap();
        assert!(u.is_complex() && u.has("SI_UNIT"));
        assert_eq!(u.record("SI_UNIT").unwrap()[0].as_enum(), Some("MILLI"));
        let x = ex.get(3).unwrap().params();
        assert_eq!(x[0].as_str(), Some("it's"));
        assert_eq!(x[1].as_str(), Some("\u{e9}"));
        assert_eq!(x[2], Param::Null);
        assert_eq!(x[3].as_ref_id(), Some(1));
        assert_eq!(x[4].as_f64(), Some(1e-3));
    }

    /// A DATA section holding `data`, with no header.
    fn data(data: &str) -> String {
        format!("ISO-10303-21;DATA;{data}ENDSEC;END-ISO-10303-21;")
    }

    fn recovering(text: &str) -> Result<(Exchange, Recovery), Error> {
        parse_recovering(text, None, MAX_BYTES, usize::MAX)
    }

    fn allowing_early_end(text: &str) -> Result<(Exchange, Option<EarlyEnd>), Error> {
        parse_with_early_end(text, None, MAX_BYTES, usize::MAX)
    }

    #[test]
    fn every_cut_keeps_only_instances_through_their_semicolon() {
        let first = "\u{feff}ISO-10303-21;\r\nHEADER;FILE_SCHEMA(('AP242'));ENDSEC;\n\
                     DATA;\n#1=POINT_REFERENCE(#20);";
        let gap = "\r\n/* ;\n#99=A(); */\n";
        // Cut before the closing dot after a blank and before the decimal point
        // of a real whose integer part alone is outside the i64 range.
        let second = "#20=(A('it''s é;\n#98=A();',\"0AB\",.T.,.T .,9223372036854775808.0) \
                      B((#1,-1.E+2),LENGTH(3.)));";
        let text = format!("{first}{gap}{second}\nENDSEC;\nEND-ISO-10303-21;");
        let strict = parse(&text).unwrap();
        let (whole, report) = allowing_early_end(&text).unwrap();
        assert_eq!(report, None);
        assert_eq!(whole.entities, strict.entities);
        assert_eq!(whole.schemas, strict.schemas);

        let start = first.len() + gap.len();
        let end = start + second.len();
        for (at, _) in text.char_indices() {
            let prefix = &text[..at];
            let result = allowing_early_end(prefix);
            assert!(parse(prefix).is_err(), "{at}");
            assert!(recovering(prefix).is_err(), "{at}");
            if at < first.len() {
                assert!(result.is_err(), "{at}");
                continue;
            }
            let (ex, report) = result.unwrap();
            let pending = (start + "#20=".len()..end).contains(&at);
            assert_eq!(
                report,
                Some(EarlyEnd {
                    line: prefix.split('\n').count(),
                    record: pending.then_some(20),
                }),
                "{at}"
            );
            assert_eq!(ex.source_bytes, at);
            assert_eq!(ex.entities.len(), if at < end { 1 } else { 2 }, "{at}");
            assert_eq!(ex.get(1).unwrap().params(), &[Param::Ref(20)]);
            assert_eq!(ex.get(20), if at < end { None } else { strict.get(20) });
        }
    }

    #[test]
    fn a_bad_last_token_is_not_an_early_end() {
        let first = "ISO-10303-21;DATA;\n#1=POINT_REFERENCE(#2);\n";
        for tail in [
            "ENDSEK",
            "ENDSEC;END-ISO-10303-22",
            "#2=()",
            "#2=A(.T);\n#3=A();",
            "#2=A(.T ; ",
            "#2=A(.T , .",
            "#2=A(.T X ",
            "#2=A(\"0AB);\n#3=A();",
            "#2=A(9223372036854775808);ENDSEC;END-ISO-10303-21;",
            "#2=A(9223372036854775808 ",
            "#2=A(9223372036854775808+",
            "#2=A(1.E--2",
            "#2=A(1E2E+",
            "#2=A(1.E+ ",
            "#2=A(#18446744073709551616",
            "#18446744073709551616",
            "#2=A(+) ;",
        ] {
            assert!(
                matches!(
                    allowing_early_end(&format!("{first}{tail}")),
                    Err(Error::Syntax { .. })
                ),
                "{tail}"
            );
        }
        let damaged = padded_data("#1=A(+);", 100);
        assert!(recovering(&damaged).is_ok());
        assert!(allowing_early_end(&damaged).is_err());
        let missing = format!("{first}ENDSEC;");
        assert_eq!(parse(&missing).unwrap_err(), Error::MissingEnd);
        assert_eq!(recovering(&missing).unwrap_err(), Error::MissingEnd);
    }

    #[test]
    fn an_early_end_cannot_hide_a_limit_or_cancellation() {
        let text = "ISO-10303-21;DATA;\n#1=POINT_REFERENCE(#2);\n#2=POINT_REFERENCE(#1";
        let refusal =
            |limits| read_exchange(text, None, limits, Mode::AllowEarlyEnd, None).unwrap_err();
        assert_eq!(
            refusal(Limits {
                entities: 1,
                ..LIMITS
            }),
            Error::TooManyEntities { limit: 1 }
        );
        assert_eq!(
            refusal(Limits {
                records: 1,
                ..LIMITS
            }),
            Error::TooManyRecords { limit: 1 }
        );
        assert_eq!(
            refusal(Limits {
                params: 1,
                ..LIMITS
            }),
            Error::TooManyParams { limit: 1 }
        );
        assert!(matches!(
            refusal(Limits {
                memory: 1,
                ..LIMITS
            }),
            Error::NeedsMemory { .. }
        ));
        assert!(matches!(
            refusal(Limits {
                bytes: text.len() - 1,
                ..LIMITS
            }),
            Error::TooLarge { .. }
        ));
        let watch = DuplicateProgress {
            reports: Cell::new(0),
            cancel_after_first_report: true,
        };
        assert_eq!(
            parse_with_early_end(text, Some(&watch), MAX_BYTES, usize::MAX).unwrap_err(),
            Error::Cancelled
        );
        // The last list or complex instance could still close. One more parameter
        // or part would exceed the limit, even if the input stops right there.
        let start = "ISO-10303-21;DATA;#1=POINT_REFERENCE(#2);#2=";
        let nested = format!(
            "{start}A({}{}",
            " ".repeat(4 * MAX_DEPTH),
            "(".repeat(MAX_DEPTH)
        );
        let complex = format!(
            "{start}({}",
            "POINT_REFERENCE()".repeat(MAX_COMPLEX_PARTS + 1)
        );
        for (prefix, extra) in [(nested, "$"), (complex, "A")] {
            assert!(allowing_early_end(&prefix).is_ok());
            assert!(matches!(
                allowing_early_end(&(prefix + extra)),
                Err(Error::Syntax { .. })
            ));
        }
    }

    fn padded_data(first: &str, count: usize) -> String {
        let mut rows = first.to_owned();
        for id in 2..=count {
            write!(rows, "\n#{id}=POINT_REFERENCE(#1);").unwrap();
        }
        data(&rows)
    }

    #[test]
    fn recovery_leaves_references_unresolved_and_reports_the_error_line() {
        let text = padded_data(
            "\n#1=(A(1) B(\n1.E+,'it''s ;\n#700=A();',\";\n#701=A();\"/* ;\n#702=A(); */));",
            100,
        );
        let line = 3;
        let message = String::from("bad number `1.E+`");
        assert_eq!(
            parse(&text).unwrap_err(),
            Error::Syntax {
                line,
                message: message.clone()
            }
        );
        let (ex, report) = recovering(&text).unwrap();
        assert_eq!(report.unreadable_total, 1);
        assert_eq!(
            report.unreadable,
            [Unreadable {
                line,
                record: 1,
                reason: message
            }]
        );
        assert_eq!(ex.entities.len(), 99);
        assert!(ex.get(1).is_none());
        assert_eq!(ex.get(2).unwrap().params(), &[Param::Ref(1)]);
        assert!(ex.get(100).is_some());
        assert!(ex.get(700).is_none());
        assert!(ex.get(701).is_none());
        assert!(ex.get(702).is_none());
    }

    #[test]
    fn recovery_keeps_intact_instances_and_does_not_guess_at_boundaries() {
        let text = padded_data("#1=A('one;\n#777=A();');#1=B();", 100);
        let strict = parse(&text).unwrap();
        let (ex, report) = recovering(&text).unwrap();
        assert_eq!(ex.entities, strict.entities);
        assert_eq!(ex.duplicates, strict.duplicates);
        assert_eq!(report, Recovery::default());
        let last = text.replace("ENDSEC;", "\n#101=A(+);\nENDSEC;");
        let (remaining, report) = recovering(&last).unwrap();
        assert_eq!(remaining.entities, strict.entities);
        assert_eq!(report.unreadable_total, 1);
        for first in [
            "#1=A(+,'open;\n#77=A();",
            "#1=A(+,/* open;\n#77=A();",
            "#1=A(+,\"open;\n#77=A();",
            "#1=A(+) \n#77=A();",
            "#1=A(+);#77=A();",
            "#1=A(+;\n#777=A();",
            "#1=A(+)\nENDSEC;\n#777=A();",
            "#1=A(+);\n#1=B();",
            "#1=A();\n#1=B(+);",
            "#1=A(+);\n#1=B(+);",
            "#1=A(+);\n#no=B();",
            "#1=A(+);\nENDSEC;\n",
        ] {
            assert!(recovering(&padded_data(first, 100)).is_err(), "{first}");
        }
        let text = padded_data("#1=A(+);", 100);
        assert!(recovering(text.trim_end_matches("END-ISO-10303-21;")).is_err());
    }

    /// The next instance starts on another line whether a comment stands before it there, on the
    /// damaged instance's line, or runs over the line end.
    #[test]
    fn recovery_resumes_after_a_comment_before_the_next_instance() {
        for first in [
            "#1=A(+);\n/* note */ #2=B();",
            "#1=A(+); /* note */\n#2=B();",
            "#1=A(+); /* a\nnote */ #2=B();",
        ] {
            let mut rows = first.to_owned();
            for id in 3..=100 {
                write!(rows, "\n#{id}=POINT_REFERENCE(#1);").unwrap();
            }
            let (ex, report) = recovering(&data(&rows)).unwrap();
            assert_eq!(report.unreadable_total, 1, "{first}");
            assert_eq!(ex.entities.len(), 99, "{first}");
            assert_eq!(ex.get(2).unwrap().name(), "B", "{first}");
        }
        let same_line = padded_data("#1=A(+); /* note */ #777=B();", 100);
        assert!(recovering(&same_line).is_err());
    }

    /// A header record nested too deeply is skipped. The limit it hit doesn't stop the recovery of
    /// a damaged instance after it, while an instance that hits the limit itself still does.
    #[test]
    fn a_limit_hit_in_the_header_does_not_stop_recovery_in_data() {
        let nested = format!("{}1{}", "(".repeat(MAX_DEPTH), ")".repeat(MAX_DEPTH));
        let file = |first: &str| {
            let rows = padded_data(first, 100);
            let rows = rows.strip_prefix("ISO-10303-21;").unwrap();
            format!("ISO-10303-21;\nHEADER;\nBAD({nested});\nENDSEC;\n{rows}")
        };
        let (ex, report) = recovering(&file("#1=A(+);")).unwrap();
        assert_eq!(report.unreadable_total, 1);
        assert_eq!(ex.entities.len(), 99);
        assert!(recovering(&file(&format!("#1=A({nested});"))).is_err());
    }

    #[test]
    fn recovery_caps_the_list_and_counts_every_damaged_instance() {
        assert!(recovering(&padded_data("#1=A(+);", 99)).is_err());
        let mut rows = String::new();
        for id in 1..=101 {
            write!(rows, "\n#{id}=POINT_REFERENCE(+);").unwrap();
        }
        let mut excess = rows.clone();
        for id in 102..=1_001 {
            write!(excess, "\n#{id}=POINT_REFERENCE(+);").unwrap();
        }
        excess.push_str(&"\n#0=POINT_REFERENCE(#1);".repeat(99_099));
        assert!(recovering(&data(&excess)).is_err());

        for id in 102..=10_100 {
            write!(rows, "\n#{id}=POINT_REFERENCE(#1);").unwrap();
        }
        let (ex, report) = recovering(&data(&rows)).unwrap();
        assert_eq!(ex.entities.len(), 9999);
        assert_eq!(report.unreadable_total, 101);
        assert_eq!(report.unreadable.len(), 100);
        assert_eq!(report.unreadable.last().unwrap().record, 100);
    }

    #[test]
    fn recovery_cannot_bypass_resource_limits() {
        let text = padded_data("#1=A(+);", 100);
        for limits in [
            Limits {
                entities: 99,
                ..LIMITS
            },
            Limits {
                records: 99,
                ..LIMITS
            },
            Limits {
                params: 99,
                ..LIMITS
            },
            Limits {
                memory: 1,
                ..LIMITS
            },
            Limits {
                bytes: text.len() - 1,
                ..LIMITS
            },
        ] {
            assert!(read_exchange(&text, None, limits, Mode::Recover, None).is_err());
        }
        let watch = DuplicateProgress {
            reports: Cell::new(1),
            cancel_after_first_report: true,
        };
        assert_eq!(
            parse_recovering(&text, Some(&watch), MAX_BYTES, usize::MAX).unwrap_err(),
            Error::Cancelled
        );
        let deep = format!("#1=A({}1{});", "(".repeat(MAX_DEPTH), ")".repeat(MAX_DEPTH));
        let complex = format!("#1=({});", "A()".repeat(MAX_COMPLEX_PARTS + 2));
        for first in [deep, complex] {
            let text = padded_data(&first, 100);
            assert_eq!(recovering(&text).unwrap_err(), parse(&text).unwrap_err());
        }
    }

    #[test]
    fn omitted_fill_area_style_name_preserves_the_fill_styles() {
        let text = data("#1=FILL_AREA_STYLE(/* unnamed */, (#2,#3));");
        let explicit = parse(&data("#1=FILL_AREA_STYLE('',(#2,#3));")).unwrap();
        let expected = explicit.get(1).unwrap().params();
        assert_eq!(parse(&text).unwrap().get(1).unwrap().params(), expected);
        assert_eq!(
            parse_limited(
                &text,
                None,
                Limits {
                    params: 3,
                    ..LIMITS
                }
            )
            .unwrap_err(),
            Error::TooManyParams { limit: 3 }
        );
        for invalid in [
            "#1=CARTESIAN_POINT(,(0.,0.,0.));",
            "#1=FILL_AREA_STYLE(,);",
            "#1=FILL_AREA_STYLE(,#2);",
            "#1=FILL_AREA_STYLE(,(,#2));",
        ] {
            assert!(parse(&data(invalid)).is_err(), "{invalid}");
        }
    }

    #[test]
    fn optional_sections_ignore_embedded_endsec() {
        let text = concat!(
            "ISO-10303-21;",
            "ANCHOR;<name>=('it''s ENDSEC; inside a string');",
            "/* ENDSEC; in a comment */ ENDSEC /* gap */ ;",
            "REFERENCE;#2=<https://example.invalid/ENDSEC;resource>;endsec ;",
            "DATA;#1=A();ENDSEC;END-ISO-10303-21;",
        );
        let ex = parse(text).unwrap();
        assert_eq!(ex.entities.len(), 1);
        assert_eq!(ex.get(1).unwrap().name(), "A");
    }

    #[test]
    fn optional_section_requires_a_real_terminator() {
        for text in [
            "ISO-10303-21;ANCHOR;<name>='ENDSEC;';",
            "ISO-10303-21;REFERENCE;#1=<ENDSEC;>;",
            "ISO-10303-21;ANCHOR;/* ENDSEC; */",
            "ISO-10303-21;ANCHOR;NOT_ENDSEC;",
        ] {
            assert!(matches!(parse(text), Err(Error::Syntax { .. })), "{text}");
        }
    }

    /// #11650: the header is metadata, so a malformed record in it must not stop the import.
    #[test]
    fn a_malformed_header_record_is_skipped() {
        let t = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''), '2;1');1');

FILE_NAME('','',(''),(''),'','sys','');

FILE_SCHEMA (('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('p',(0.,1.,2.));
ENDSEC;
END-ISO-10303-21;
";
        let ex = parse(t).unwrap();
        // The records after the broken one are still read.
        assert_eq!(ex.originating_system, "sys");
        assert_eq!(ex.schemas, vec!["AUTOMOTIVE_DESIGN"]);
        assert_eq!(ex.get(1).unwrap().name(), "CARTESIAN_POINT");
        // A header with nothing after the junk to resume at is still an error.
        assert!(
            parse(
                "ISO-10303-21;
HEADER;
FILE_NAME('a');junk').;ENDSEC;DATA;ENDSEC;END-ISO-10303-21;"
            )
            .is_err()
        );
    }

    /// #11650: skipping bad header records stops at DATA when the header's `ENDSEC;` is
    /// missing, so the entities are not skipped as header records and the file is an error.
    #[test]
    fn a_header_without_endsec_does_not_swallow_the_data_section() {
        for data in ["DATA;", "DATA('d', ('AUTOMOTIVE_DESIGN'));"] {
            let t = format!(
                "ISO-10303-21;\nHEADER;\nBAD;\n{data}\n#1=A();\nENDSEC;\nEND-ISO-10303-21;\n"
            );
            let e = parse(&t).unwrap_err().to_string();
            assert!(e.contains("line 4"), "{e}");
        }
    }

    /// #11650: many bad header records in a row are skipped in time that grows with the file,
    /// and the error after them still names the right line.
    #[test]
    fn many_bad_header_records_are_skipped_in_one_pass() {
        let n = 100_000;
        let bad = "BAD;\n".repeat(n);
        let ok = format!(
            "ISO-10303-21;\nHEADER;\n{bad}ENDSEC;\nDATA;\n#1=A();\nENDSEC;\nEND-ISO-10303-21;\n"
        );
        assert_eq!(parse(&ok).unwrap().get(1).unwrap().name(), "A");
        let broken =
            format!("ISO-10303-21;\nHEADER;\n{bad}DATA;\n#1=A();\nENDSEC;\nEND-ISO-10303-21;\n");
        let e = parse(&broken).unwrap_err().to_string();
        assert!(e.contains(&format!("line {}", n + 3)), "{e}");
    }

    #[test]
    fn short_entity_names_read_as_their_long_names() {
        let ex = parse(&data(
            "#1=CRTPNT('',(0.,1.,2.));#2=PLYLP('',(#1));#3=SOME_SHRT('');#4=VRTPNT('',#1);#5=FCBND('',#2,.T.);",
        ))
        .unwrap();
        let name = |id: u64| ex.get(id).map(|e| e.name().to_string());
        assert_eq!(name(1).as_deref(), Some("CARTESIAN_POINT"));
        assert_eq!(name(2).as_deref(), Some("POLY_LOOP"));
        assert_eq!(name(4).as_deref(), Some("VERTEX_POINT"));
        assert_eq!(name(5).as_deref(), Some("FACE_BOUND"));
        // A name outside the table is kept as written.
        assert_eq!(name(3).as_deref(), Some("SOME_SHRT"));
    }

    /// The table is ISO's short-names file in short-name order, each short and each long name
    /// once, which the binary search in [`long_name`] needs.
    #[test]
    fn the_short_names_are_sorted_and_each_name_is_once() {
        assert!(
            SHORT_NAMES.windows(2).all(|w| w[0].0 < w[1].0),
            "sorted by short name, no repeats"
        );
        let longs: BTreeSet<_> = SHORT_NAMES.iter().map(|(_, long)| *long).collect();
        assert_eq!(
            longs.len(),
            SHORT_NAMES.len(),
            "a long name given two short names"
        );
        for (short, long) in SHORT_NAMES {
            assert_eq!(long_name(short.to_string()), long);
        }
    }

    /// #36579's names: the representation, the units of a complex instance and a cylinder's
    /// surface, written short, read as their long names.
    #[test]
    fn the_short_names_of_an_nx_ap203_file_read_as_their_long_names() {
        let ex = parse(&data(
            "#1=ABSR('',(#2),#3);#2=CYLSRF('',#4,5.);#3=(GMRPCN(3)GUAC((#5))RPRCNT('',''));\
             #5=(LNGUNT()NMDUNT(*)SUNT(.MILLI.,.METRE.));",
        ))
        .unwrap();
        let name = |id: u64| ex.get(id).map(|e| e.name().to_string());
        assert_eq!(
            name(1).as_deref(),
            Some("ADVANCED_BREP_SHAPE_REPRESENTATION")
        );
        assert_eq!(name(2).as_deref(), Some("CYLINDRICAL_SURFACE"));
        let parts = |id: u64| {
            let e = ex.get(id).unwrap();
            [
                "GEOMETRIC_REPRESENTATION_CONTEXT",
                "GLOBAL_UNIT_ASSIGNED_CONTEXT",
                "REPRESENTATION_CONTEXT",
                "LENGTH_UNIT",
                "NAMED_UNIT",
                "SI_UNIT",
            ]
            .into_iter()
            .filter(|n| e.has(n))
            .collect::<Vec<_>>()
        };
        assert_eq!(
            parts(3),
            [
                "GEOMETRIC_REPRESENTATION_CONTEXT",
                "GLOBAL_UNIT_ASSIGNED_CONTEXT",
                "REPRESENTATION_CONTEXT"
            ]
        );
        assert_eq!(parts(5), ["LENGTH_UNIT", "NAMED_UNIT", "SI_UNIT"]);
    }

    #[test]
    fn an_apostrophe_the_writer_did_not_double_stays_in_the_text() {
        // Some writers put names like `Brut d'usinage` in strings without doubling the quote
        // (#21177). A lone quote that is not followed by `,` or `)` is part of the text.
        let ex = parse(
            "ISO-10303-21;HEADER;
FILE_NAME('Brut d'usinage.STEP','',(''),(''),'','','');
ENDSEC;DATA;
#1=PRODUCT('Brut d'usinage','l' atelier','',(#3));
#2=A('d''usinage','it''s' , 'x' /* c */ ,'q''');
#3=B('a'b'c' );
#4=DOCUMENT_FILE('D\\X2\\00e9\\X0\\faut_Brut d'usinage_.STEP','',$);
ENDSEC;END-ISO-10303-21;",
        )
        .unwrap();
        let s = |id: u64, k: usize| ex.get(id).and_then(|e| e.params()[k].as_str());
        assert_eq!(ex.header.file_name, "Brut d'usinage.STEP");
        assert_eq!(s(1, 0), Some("Brut d'usinage"));
        assert_eq!(
            s(1, 1),
            Some("l' atelier"),
            "a blank after the quote is still text"
        );
        assert_eq!(s(1, 2), Some(""));
        // Doubled quotes, blanks and comments before the comma read as before.
        assert_eq!(s(2, 0), Some("d'usinage"));
        assert_eq!(s(2, 1), Some("it's"));
        assert_eq!(s(2, 2), Some("x"));
        assert_eq!(s(2, 3), Some("q'"));
        assert_eq!(s(3, 0), Some("a'b'c"));
        assert_eq!(s(4, 0), Some("Défaut_Brut d'usinage_.STEP"));
        assert_eq!(ex.get(4).map(|e| e.params().len()), Some(3));
    }

    #[test]
    fn hostile_text_is_an_error() {
        for t in [
            String::new(),
            "garbage".into(),
            "ISO-10303-21;".into(),
            "ISO-10303-21;DATA;#1=A(".into(),
            "ISO-10303-21;DATA;#1=A('x".into(),
            "ISO-10303-21;DATA;#1=A(/*".into(),
            data("#=A();"),
            data("#99999999999999999999999=A();"),
            // An exponent written with a fraction is no number: `bad number`.
            data("#1=A(1e999999.);"),
            // A number needs a digit before its exponent.
            data("#1=A(.);"),
            data("#1=A(+.);"),
            data("#1=A(-.E3);"),
            // An integer beyond i64 is refused, not read as a real.
            data("#1=A(99999999999999999999);"),
        ] {
            assert!(parse(&t).is_err(), "{t:?} parsed");
        }
        // A real beyond f64 parses as infinity, which `as_f64` refuses where it is used.
        let big = parse(&data("#1=A(1.E999999);")).unwrap();
        let p = &big.get(1).unwrap().params()[0];
        assert_eq!(*p, Param::Real(f64::INFINITY));
        assert_eq!(p.as_f64(), None);
        // A byte order mark before the header is skipped.
        assert!(parse(&format!("\u{feff}{}", data(""))).is_ok());
        let deep = format!(
            "ISO-10303-21;DATA;#1=A({}{});ENDSEC;END-ISO-10303-21;",
            "(".repeat(10_000),
            ")".repeat(10_000)
        );
        assert!(parse(&deep).is_err());
        let dup = parse("ISO-10303-21;DATA;#1=A(1);#1=B();ENDSEC;END-ISO-10303-21;").unwrap();
        assert_eq!(dup.duplicates, vec![1]);
        assert_eq!(dup.get(1).unwrap().name(), "A");
        assert_eq!(decode_string(b"\\X\\E9"), "\u{e9}");
        assert_eq!(decode_string(b"a\\X2\\00E900E8\\X0\\b"), "a\u{e9}\u{e8}b");
        assert_eq!(decode_string(b"\\"), "\\");
        // One run per character, as SolidCraft's `step_out` writes them (SolidCraft #2344).
        assert_eq!(
            decode_string(b"\\X2\\5706\\X0\\\\X2\\89D2\\X0\\20"),
            "\u{5706}\u{89d2}20"
        );
        assert_eq!(
            decode_string(b"\\X4\\0001F600\\X0\\\\X2\\00E9\\X0\\\\S\\a"),
            "\u{1f600}\u{e9}\u{e1}"
        );
        // `\S\` takes a basic-alphabet character; before a UTF-8 one it is kept as written.
        assert_eq!(decode_string("\\S\\\u{e9}".as_bytes()), "\\S\\\u{e9}");
    }

    /// The decoded text, with the windows its terminator searches compare counted: the test
    /// stops at the first one beyond the text's length, which a decoder searching the same
    /// tail again reaches.
    fn decode_counted(raw: &[u8]) -> String {
        let mut steps = 0;
        decode_string_with(raw, |rest| {
            rest.windows(4).position(|w| {
                steps += 1;
                assert!(
                    steps <= raw.len(),
                    "more search steps than {} bytes",
                    raw.len()
                );
                w == b"\\X0\\"
            })
        })
    }

    #[test]
    fn run_terminators_are_searched_once() {
        // The space keeps a tag's closing backslash from pairing with the next tag's opening one
        // as an escaped `\\`, which would leave only the first tag to search from.
        for tag in [&b"\\X2\\ "[..], b"\\X4\\ "] {
            let raw = tag.repeat(100_000);
            // No `\X0\` anywhere: every tag is kept as written.
            assert_eq!(decode_counted(&raw).as_bytes(), raw.as_slice());
        }
        let raw = b"\\X2\\00E9\\X0\\".repeat(100_000);
        assert_eq!(decode_counted(&raw), "\u{e9}".repeat(100_000));
    }

    #[test]
    fn parameters_are_counted_against_the_limit() {
        // `$`, the list, its `$`, the typed value and its `1.`: five parameters.
        let t = data("#1=A($,($),T(1.));");
        let at = |params| parse_limited(&t, None, Limits { params, ..LIMITS });
        assert!(at(5).is_ok());
        assert_eq!(at(4).unwrap_err(), Error::TooManyParams { limit: 4 });
        // The count runs over the whole file, not one entity.
        let two = data("#1=A($,$);#2=A($,$);");
        assert_eq!(
            parse_limited(
                &two,
                None,
                Limits {
                    params: 3,
                    ..LIMITS
                }
            )
            .unwrap_err(),
            Error::TooManyParams { limit: 3 }
        );
    }

    #[test]
    fn compact_numeric_lists_keep_absolute_and_memory_limits() {
        let mut text = data(&format!(
            "#1=IFCCARTESIANPOINTLIST3D(({}(0,0,0)));",
            "(0,0,0),".repeat(2047)
        ));
        text.insert(0, '\u{feff}');
        assert!(matches!(parse(&text), Err(Error::TooManyParams { .. })));
        let parsed = parse_compact_with(&text, None).unwrap();
        assert_eq!(
            parsed.source_bytes,
            text.len(),
            "includes the byte order mark"
        );
        let params = parsed.entities.get(&1).unwrap().params();
        assert!(matches!(params.first(), Some(Param::List(points)) if points.len() == 2048));
        let limits = Limits {
            bytes_per_param: 2,
            params: 2048,
            ..LIMITS
        };
        assert_eq!(
            parse_limited(&text, None, limits).unwrap_err(),
            Error::TooManyParams { limit: 2048 }
        );
        let needed = text.len() * PEAK_PER_BYTE * 2;
        let limits = Limits {
            bytes_per_param: 2,
            memory: needed - 1,
            ..LIMITS
        };
        assert_eq!(
            parse_limited(&text, None, limits).unwrap_err(),
            Error::NeedsMemory {
                needed,
                available: needed - 1
            }
        );
    }

    #[test]
    fn records_are_counted_against_the_limit() {
        // Empty parts of complex instances hold no parameter but each is a record.
        let t = data("#1=(A()B()C());");
        let at = |records| parse_limited(&t, None, Limits { records, ..LIMITS });
        assert!(at(3).is_ok());
        assert_eq!(at(2).unwrap_err(), Error::TooManyRecords { limit: 2 });
        // The count runs over the whole file, simple instances included.
        let two = data("#1=(A()B());#2=C();");
        assert_eq!(
            parse_limited(
                &two,
                None,
                Limits {
                    records: 2,
                    ..LIMITS
                }
            )
            .unwrap_err(),
            Error::TooManyRecords { limit: 2 }
        );
    }

    #[test]
    fn a_raised_size_limit_reads_a_longer_text_and_raises_the_counts_with_it() {
        let t = data("#1=A($);");
        let small = Limits {
            bytes: t.len() - 1,
            ..LIMITS
        };
        assert_eq!(
            parse_limited(&t, None, small).unwrap_err(),
            Error::TooLarge {
                bytes: t.len(),
                limit: t.len() - 1
            }
        );
        assert!(
            parse_limited(
                &t,
                None,
                Limits {
                    bytes: t.len(),
                    ..LIMITS
                }
            )
            .is_ok()
        );
        // The message names the limit in force, not the default (#13329).
        let e = Error::TooLarge {
            bytes: 909 << 20,
            limit: 2048 << 20,
        };
        assert_eq!(e.to_string(), "STEP file too large (909 MB, limit 2048 MB)");
        // A raised size raises every count by the same factor; a lower one changes nothing.
        assert_eq!(Limits::for_bytes(0), LIMITS);
        assert_eq!(Limits::for_bytes(MAX_BYTES), LIMITS);
        assert_eq!(
            Limits::for_bytes(4 * MAX_BYTES),
            Limits {
                bytes: 4 * MAX_BYTES,
                entities: min(4 * MAX_BYTES / BYTES_PER_RECORD, MAX_COUNT),
                records: min(4 * MAX_BYTES / BYTES_PER_RECORD, MAX_COUNT),
                params: min(4 * MAX_BYTES / BYTES_PER_PARAM, MAX_COUNT),
                bytes_per_param: BYTES_PER_PARAM,
                memory: usize::MAX,
            }
        );
    }

    /// A text whose reading would take more memory than the caller can spare is refused before
    /// anything is read, by name and with the memory it needs; the same text reads when the
    /// memory is there.
    #[test]
    fn a_text_needing_more_memory_than_is_available_is_refused_with_what_it_needs() {
        let text = include_str!("../../tests/fixtures/discord-2026-10-30-fillet.step");
        let needed = text.len() * PEAK_PER_BYTE;
        assert!(parse_with_budget(text, None, MAX_BYTES, needed).is_ok());
        let refused = parse_with_budget(text, None, MAX_BYTES, needed - 1).unwrap_err();
        assert_eq!(
            refused,
            Error::NeedsMemory {
                needed,
                available: needed - 1
            }
        );
        let big = Error::NeedsMemory {
            needed: 11 << 30,
            available: 8 << 30,
        };
        assert_eq!(
            big.to_string(),
            "STEP file needs about 11264 MB of memory to read, more than the 8192 MB available for it"
        );
        // The check comes first: it reads nothing, not even the header.
        assert_eq!(
            parse_with_budget("not a step file", None, MAX_BYTES, 1).unwrap_err(),
            Error::NeedsMemory {
                needed: 15 * PEAK_PER_BYTE,
                available: 1
            }
        );
        // Asked before the file is read, the answer is the same.
        assert_eq!(check_memory(text.len(), needed), Ok(()));
        assert_eq!(check_memory(text.len(), needed - 1), Err(refused));
    }

    /// A text's counts are held to what a real file of its own length holds, so a hostile text
    /// well within the size limit can't make the parse hold more than [`PEAK_PER_BYTE`] times
    /// its size.
    #[test]
    fn a_text_s_counts_follow_its_own_length() {
        // `$,` is two bytes a parameter, half the density any real file reaches.
        let dense = data(&format!("#1=A({}$);", "$,".repeat(400)));
        assert_eq!(
            parse_limited(&dense, None, LIMITS).unwrap_err(),
            Error::TooManyParams {
                limit: dense.len() / BYTES_PER_PARAM
            }
        );
        // At a real density the same count of parameters is read.
        let real = data(&format!("#1=A({}$);", "1.5,".repeat(400)));
        assert!(parse_limited(&real, None, LIMITS).is_ok());
    }

    /// #15588: a 350 MB file was refused for its parameter count although the size limit is
    /// 512 MB, because the counts allowed one parameter for every 27 bytes and real files spend
    /// 9 to 14. The counts now follow the size at a real file's density, so a real file the size
    /// limit lets through is read.
    #[test]
    fn a_real_file_within_the_size_limit_is_not_refused_for_its_counts() {
        let text = include_str!("../../tests/fixtures/discord-2026-10-30-fillet.step");
        assert!(parse_limited(text, None, Limits::at_density(text.len())).is_ok());
        // The old counts, scaled to this text's size, refused it.
        let old = |count: u128| {
            usize::try_from(count * text.len() as u128 / (512u128 << 20)).unwrap_or(usize::MAX)
        };
        let refused = parse_limited(
            text,
            None,
            Limits {
                bytes: text.len(),
                entities: old(20_000_000),
                records: old(20_000_000),
                params: old(20_000_000),
                bytes_per_param: BYTES_PER_PARAM,
                memory: usize::MAX,
            },
        );
        assert!(
            matches!(refused, Err(Error::TooManyParams { .. })),
            "{refused:?}"
        );
        // The densest corpus file, about 5.4 bytes a parameter, is read at the size limit, and
        // so are the densest corpus files' instances, about 38 bytes each. A 32-bit target keeps
        // its counts at MAX_COUNT instead.
        #[cfg(target_pointer_width = "64")]
        const {
            assert!(MAX_PARAMS as u128 * 54 >= MAX_BYTES as u128 * 10);
            assert!(MAX_RECORDS as u128 * 38 >= MAX_BYTES as u128);
            assert!(MAX_ENTITIES as u128 * 38 >= MAX_BYTES as u128);
        }
        #[cfg(not(target_pointer_width = "64"))]
        const {
            assert!(MAX_PARAMS == MAX_COUNT && MAX_RECORDS == MAX_COUNT);
            assert!(MAX_ENTITIES == MAX_COUNT);
        }
    }

    struct DuplicateProgress {
        reports: Cell<usize>,
        cancel_after_first_report: bool,
    }

    impl Progress for DuplicateProgress {
        fn cancelled(&self) -> bool {
            self.cancel_after_first_report && self.reports.get() > 0
        }

        fn progress(&self, stage: &'static str, done: usize, total: usize) {
            assert_eq!(stage, "reading");
            assert!(done <= total);
            self.reports.set(self.reports.get() + 1);
        }
    }

    #[test]
    fn repeated_instances_still_report_progress_and_allow_cancellation() {
        let text = data(&"#1=A('repeated instance with enough bytes');".repeat(9000));
        let watch = DuplicateProgress {
            reports: Cell::new(0),
            cancel_after_first_report: false,
        };
        let ex = parse_with(&text, Some(&watch)).unwrap();
        assert_eq!(ex.entities.len(), 1);
        assert_eq!(ex.duplicates.len(), 8999);
        assert_eq!(watch.reports.get(), 3);
        let watch = DuplicateProgress {
            reports: Cell::new(0),
            cancel_after_first_report: true,
        };
        assert!(matches!(
            parse_with(&text, Some(&watch)),
            Err(Error::Cancelled)
        ));
        assert_eq!(watch.reports.get(), 1);
    }

    #[test]
    fn duplicate_instances_count_against_the_entity_limit() {
        let limits = Limits {
            entities: 2,
            ..LIMITS
        };
        assert!(parse_limited(&data("#1=A();#2=A();"), None, limits).is_ok());
        assert_eq!(
            parse_limited(&data("#1=A();#1=A();#1=A();"), None, limits).unwrap_err(),
            Error::TooManyEntities { limit: 2 }
        );
    }

    #[test]
    fn duplicate_instances_do_not_suppress_cancellation() {
        struct Watch(Cell<bool>);
        impl Progress for Watch {
            fn cancelled(&self) -> bool {
                self.0.get()
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {
                self.0.set(true);
            }
        }
        let text = data(&"#1=IFCCARTESIANPOINT((0.,0.,0.));\n".repeat(4097));
        let watch = Watch(Cell::new(false));
        assert_eq!(
            parse_with(&text, Some(&watch)).unwrap_err(),
            Error::Cancelled
        );
    }
}
