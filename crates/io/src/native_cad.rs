//! Other CAD formats read through [cadmpeg](https://github.com/cadmpeg/cadmpeg): FreeCAD
//! `.FCStd` files are read, and Rhino `.3dm` and OpenUSD files read and written
//! ([`usd`], [`cadmpeg_export`]); STEP and IGES files are read when the cadmpeg reader is
//! chosen ([`cadmpeg_step_records`], [`cadmpeg_iges_records`]) and written through it. cadmpeg decodes the file into its neutral model (CADIR). By default
//! cadmpeg's STEP writer restates that as STEP, which the Import feature then reads and keeps like
//! any STEP file ([`native_cad_to_step`]); with [`crate::StepReader::Cadmpeg`] (the Preferences
//! switch "Import with cadmpeg", off by default) the model is read straight into B-rep records
//! ([`native_cad_records`]) and the Import feature keeps those records, with no STEP text in between.
//!
//! Only codecs for open formats are compiled in (the workspace enables cadmpeg-registry's
//! `fcstd`, `iges`, `rhino`, `step` and `usd` features alone). cadmpeg's codecs for commercial formats, and its
//! `sat` codec (a ShapeManager stream decoder that reads ACIS as one dialect), are not built.
//!
//! Every file is decoded, and every model read into records, by `crates/cadmpeg`
//! ([`solidcraft_cadmpeg::import`], and `solidcraft_cadmpeg::staged` for the routes that have not
//! moved behind its API yet); this module chooses the format and keeps what the Import feature
//! needs. An export writes the design into cadmpeg's model directly (`cadir_out`) and cadmpeg's
//! writer writes the file (`export`). A cadmpeg-based STEP reader could be added here later and chosen by a setting, to
//! compare with our own STEP reader, without changing that reader.

/// File extensions read through cadmpeg (lower case).
pub const NATIVE_CAD_EXTS: [&str; 2] = ["fcstd", "3dm"];

/// Is this a FreeCAD or Rhino file name (any case)?
pub fn is_native_cad_path(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| NATIVE_CAD_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Is this a FreeCAD file name (any case)?
pub fn is_freecad_path(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("fcstd"))
}

/// Whether `bytes` are a FreeCAD design, from the contents alone: the file's name is not used
/// (a Rhino file can be called `.FCStd`, and a FreeCAD file `.3dm`). Panics inside cadmpeg
/// become `false`.
pub fn detects_freecad(bytes: &[u8]) -> bool {
    solidcraft_cadmpeg::detect(bytes) == Some(solidcraft_cadmpeg::Format::FreeCad)
}

/// A file read by cadmpeg into an import kept as B-rep records.
#[derive(Clone, Debug)]
pub struct RecordsRead {
    /// The records; their `system` is the program that wrote the file, named as SolidCraft's own
    /// reader names it: a STEP header's originating system, an IGES file's native system ID.
    pub records: solidcraft_kernel::ImportRecords,
    /// What cadmpeg could not bring over.
    pub warnings: Vec<String>,
    /// Whether the contents are a FreeCAD design.
    pub freecad: bool,
    /// A STEP file's FILE_NAME preprocessor version and FILE_DESCRIPTION text, as SolidCraft's
    /// own reader reads them (with the program, they say whether the file has Y up); empty for
    /// other files.
    pub preprocessor: String,
    pub description: String,
}

/// The program that wrote a file, as its header names it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Producer {
    system: String,
    preprocessor: String,
    description: String,
}

/// Bytes at the start of a STEP file read for its header, at most.
const STEP_HEADER_BYTES: usize = 256 << 10;
/// `ENDSEC` keywords tried as the end of a STEP file's header, at most.
const STEP_HEADER_ENDS: usize = 64;

/// A STEP file's FILE_NAME originating system and preprocessor version and its FILE_DESCRIPTION,
/// read by SolidCraft's own STEP parser from the file's HEADER section alone, so they are exactly
/// what a read of the whole file with SolidCraft's reader gives. cadmpeg's STEP decoder (0.6.12)
/// checks the header and keeps none of it. The header ends at an `ENDSEC`; one inside a string or
/// comment is not it, so each is tried in turn until the header parses. Empty when the start of
/// the file holds no header that parses.
fn step_producer(bytes: &[u8]) -> Producer {
    let head = match bytes.get(..STEP_HEADER_BYTES) {
        // The whole prefix, a header followed by a long line included; only a UTF-8 character
        // the limit splits is left out, so the prefix decodes as the whole file does.
        Some(head) => match std::str::from_utf8(head) {
            Err(e) if e.error_len().is_none() => head.get(..e.valid_up_to()).unwrap_or(head),
            _ => head,
        },
        None => bytes,
    };
    let text = crate::step_text(head);
    let mut from = 0;
    for _ in 0..STEP_HEADER_ENDS {
        let Some(end) = next_end_section(&text, from) else { break };
        let header = format!("{};\nEND-ISO-10303-21;\n", text.get(..end).unwrap_or_default());
        if let Ok(ex) = solidcraft_kernel::api::record::step::p21::parse(&header) {
            return Producer { system: ex.originating_system, preprocessor: ex.preprocessor, description: ex.description };
        }
        from = end;
    }
    Producer::default()
}

/// The offset just past the next `ENDSEC` keyword in `text` at or after `from` that is not
/// inside a quoted string or a comment, the keyword included. A header field's text or a comment
/// can hold the keyword, and one that ends nothing must not be tried as the header's end or use
/// up the tries.
fn next_end_section(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let (mut at, mut quoted) = (from, false);
    while at < bytes.len() {
        match *bytes.get(at)? {
            // A quote is written doubled inside a string.
            b'\'' if quoted && bytes.get(at + 1) == Some(&b'\'') => at += 2,
            b'\'' => {
                quoted = !quoted;
                at += 1;
            }
            // A comment runs to its `*/` and may hold the keyword; one never closed leaves no
            // keyword after it.
            b'/' if !quoted && bytes.get(at + 1) == Some(&b'*') => {
                let comment = text.get(at + 2..)?;
                at = at + 2 + comment.find("*/")? + "*/".len();
            }
            b'E' if !quoted && text.get(at..).is_some_and(|rest| rest.starts_with("ENDSEC")) => return Some(at + "ENDSEC".len()),
            _ => at += 1,
        }
    }
    None
}

/// Normalize non-standard `{...}` suffixes inside `FILE_SCHEMA((...))` entries of a STEP file's
/// `HEADER;` section so cadmpeg's strict ASN.1 OID validator admits them (for example
/// `'AUTOMOTIVE_DESIGN {UNKNOWN IMPLEMENTATION LEVEL}'` -> `'AUTOMOTIVE_DESIGN'`).
///
/// Bare schema names and valid ASN.1 OID suffixes (such as `{ 1 0 10303 214 1 1 1 1 }` or
/// `{ 1 0 10303 442 1 1 4 }`) are left untouched with no allocation. Only the `HEADER;` section
/// before `ENDSEC;` is inspected, so the `DATA;` section is never altered.
fn normalize_step_file_schema(bytes: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let header_slice = &bytes[..bytes.len().min(STEP_HEADER_BYTES)];
    let mut scan = StepHeaderScanner::new(header_slice);
    // Optional UTF-8 BOM at the start of the file.
    if scan.bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        scan.at = 3;
    }
    if scan.read_keyword().as_deref() != Some("ISO-10303-21") || !scan.eat_byte(b';') {
        return std::borrow::Cow::Borrowed(bytes);
    }
    if scan.read_keyword().as_deref() != Some("HEADER") || !scan.eat_byte(b';') {
        return std::borrow::Cow::Borrowed(bytes);
    }

    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    while let Some(kw) = scan.read_keyword() {
        match kw.as_str() {
            "ENDSEC" | "DATA" => break,
            "FILE_SCHEMA" => {
                if !scan.collect_file_schema_edits(&mut edits) {
                    break;
                }
            }
            _ => {
                if !scan.skip_statement() {
                    break;
                }
            }
        }
    }

    if edits.is_empty() {
        return std::borrow::Cow::Borrowed(bytes);
    }

    let mut out = Vec::with_capacity(bytes.len());
    let mut cursor = 0;
    for (range, replacement) in edits {
        out.extend_from_slice(&bytes[cursor..range.start]);
        out.extend_from_slice(replacement.as_bytes());
        cursor = range.end;
    }
    out.extend_from_slice(&bytes[cursor..]);
    std::borrow::Cow::Owned(out)
}

/// Byte-oriented scanner over a STEP Part 21 `HEADER;` section.
struct StepHeaderScanner<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> StepHeaderScanner<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn skip_comment(&mut self) -> bool {
        if !self.bytes[self.at..].starts_with(b"/*") {
            return false;
        }
        self.at += 2;
        if let Some(rel) = self.bytes[self.at..].windows(2).position(|w| w == b"*/") {
            self.at += rel + 2;
            true
        } else {
            false
        }
    }

    fn skip_trivia(&mut self) -> bool {
        loop {
            while self.bytes.get(self.at).is_some_and(|b| b.is_ascii_control() || *b == b' ') {
                self.at += 1;
            }
            if self.bytes[self.at..].starts_with(b"\\N\\") || self.bytes[self.at..].starts_with(b"\\F\\") {
                self.at += 3;
                continue;
            }
            if self.bytes[self.at..].starts_with(b"/*") {
                if !self.skip_comment() {
                    return false;
                }
                continue;
            }
            return true;
        }
    }

    fn read_keyword(&mut self) -> Option<String> {
        if !self.skip_trivia() {
            return None;
        }
        let first = *self.bytes.get(self.at)?;
        if !(first.is_ascii_alphabetic() || first == b'_' || first == b'!') {
            return None;
        }
        let mut out = String::new();
        out.push(first.to_ascii_uppercase() as char);
        self.at += 1;
        while let Some(&b) = self.bytes.get(self.at) {
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                if out.len() < 64 {
                    out.push(b.to_ascii_uppercase() as char);
                }
                self.at += 1;
            } else if b.is_ascii_control() {
                self.at += 1;
            } else {
                break;
            }
        }
        Some(out)
    }

    fn eat_byte(&mut self, expected: u8) -> bool {
        if !self.skip_trivia() {
            return false;
        }
        if self.bytes.get(self.at) == Some(&expected) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn read_string(&mut self) -> Option<(usize, usize)> {
        if !self.skip_trivia() || self.bytes.get(self.at) != Some(&b'\'') {
            return None;
        }
        self.at += 1;
        let start = self.at;
        while self.at < self.bytes.len() {
            if self.bytes[self.at] == b'\'' {
                if self.bytes.get(self.at + 1) == Some(&b'\'') {
                    self.at += 2;
                    continue;
                }
                let end = self.at;
                self.at += 1;
                return Some((start, end));
            }
            self.at += 1;
        }
        None
    }

    fn skip_statement(&mut self) -> bool {
        while self.at < self.bytes.len() {
            match self.bytes[self.at] {
                b';' => {
                    self.at += 1;
                    return true;
                }
                b'\'' => {
                    if self.read_string().is_none() {
                        return false;
                    }
                }
                b'/' if self.bytes.get(self.at + 1) == Some(&b'*') => {
                    if !self.skip_comment() {
                        return false;
                    }
                }
                _ => self.at += 1,
            }
        }
        false
    }

    /// Parse `(( 'schema1', 'schema2', ... ));` after `FILE_SCHEMA` and append any string-content
    /// replacements needed for non-OID `{...}` suffixes.
    fn collect_file_schema_edits(&mut self, edits: &mut Vec<(std::ops::Range<usize>, String)>) -> bool {
        let start = self.at;
        if !self.eat_byte(b'(') || !self.eat_byte(b'(') {
            self.at = start;
            return self.skip_statement();
        }
        let mut pending = Vec::new();
        if !self.skip_trivia() {
            return false;
        }
        if self.bytes.get(self.at) == Some(&b')') {
            self.at += 1;
        } else {
            loop {
                let Some((s, e)) = self.read_string() else {
                    self.at = start;
                    return self.skip_statement();
                };
                if let Some(stripped) = strip_invalid_schema_oid(&self.bytes[s..e]) {
                    pending.push((s..e, stripped));
                }
                if !self.skip_trivia() {
                    return false;
                }
                match self.bytes.get(self.at) {
                    Some(&b',') => self.at += 1,
                    Some(&b')') => {
                        self.at += 1;
                        break;
                    }
                    _ => {
                        self.at = start;
                        return self.skip_statement();
                    }
                }
            }
        }
        if !self.eat_byte(b')') || !self.eat_byte(b';') {
            self.at = start;
            return self.skip_statement();
        }
        edits.extend(pending);
        true
    }
}

/// If `raw` (the bytes inside quotes of a `FILE_SCHEMA` entry) has a valid schema name followed
/// by a `{...}` suffix that cadmpeg's strict ASN.1 OID validator would reject (such as
/// `{UNKNOWN IMPLEMENTATION LEVEL}`), return the bare schema name. Otherwise return `None` so the
/// original bytes remain untouched.
fn strip_invalid_schema_oid(raw: &[u8]) -> Option<String> {
    // Bail out on STEP Part 21 escape sequences (`\X\`, `\S\`, `\\`, etc.) so we never rewrite
    // escaped string contents.
    if !raw.contains(&b'{') || raw.contains(&b'\\') {
        return None;
    }
    // Part 21 ignores ASCII control bytes (such as line breaks) inside string literals.
    let cleaned: Vec<u8> = raw.iter().copied().filter(|b| !b.is_ascii_control()).collect();
    let text = std::str::from_utf8(&cleaned).ok()?.trim();
    let (name, rest) = text.split_once('{')?;
    let oid = rest.strip_suffix('}')?;
    let name = name.trim_end();
    if !is_valid_schema_name(name) || is_valid_schema_oid(oid) {
        return None;
    }
    Some(name.to_string())
}

fn is_valid_schema_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 1024 && bytes.next().is_some_and(|b| b.is_ascii_alphabetic()) && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Whether `oid` (the text between `{` and `}` in a `FILE_SCHEMA` identifier) parses as an ASN.1
/// object identifier as cadmpeg's STEP parser checks it: at least two whitespace-separated
/// components, each a decimal integer (optional leading `-`), a lowercase ASN.1 identifier, or
/// `name(number)` / `name(name)`.
fn is_valid_schema_oid(oid: &str) -> bool {
    let mut components = oid.split_whitespace();
    let (Some(first), Some(second)) = (components.next(), components.next()) else {
        return false;
    };
    [first, second].into_iter().chain(components).all(is_valid_schema_oid_component)
}

fn is_valid_schema_oid_component(component: &str) -> bool {
    if is_valid_schema_oid_name(component) {
        return true;
    }
    if let Some((name, inner)) = component.split_once('(') {
        let Some(inner) = inner.strip_suffix(')') else {
            return false;
        };
        return is_valid_schema_oid_name(name) && (is_valid_schema_oid_name(inner) || is_valid_schema_oid_signed_number(inner));
    }
    is_valid_schema_oid_signed_number(component)
}

fn is_valid_schema_oid_signed_number(value: &str) -> bool {
    let unsigned = value.strip_prefix('-').unwrap_or(value);
    !unsigned.is_empty() && unsigned.bytes().all(|b| b.is_ascii_digit()) && (unsigned == "0" || !unsigned.starts_with('0'))
}

fn is_valid_schema_oid_name(value: &str) -> bool {
    let mut bytes = value.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    let mut previous_hyphen = false;
    for b in bytes {
        if b.is_ascii_alphanumeric() {
            previous_hyphen = false;
        } else if b == b'-' && !previous_hyphen {
            previous_hyphen = true;
        } else {
            return false;
        }
    }
    !value.ends_with('-')
}

/// The size limit every file is read with through `crates/cadmpeg`, which scales cadmpeg's decode
/// caps: the import limit ("Largest file to open").
fn cadmpeg_limit() -> u64 {
    crate::limits::Kind::Step.limit()
}

/// How SolidCraft reads a file with `crates/cadmpeg`: the import size limit ([`cadmpeg_limit`]),
/// and an IGES file's program named as SolidCraft's own IGES reader names it, its text encoding
/// detected ([`crate::iges_decoder`]).
fn cadmpeg_options(name: &str) -> solidcraft_cadmpeg::ImportOptions {
    solidcraft_cadmpeg::ImportOptions {
        max_bytes: cadmpeg_limit(),
        iges_system: |global| solidcraft_kernel::iges_native_system_bytes(global, &crate::iges_decoder(global)),
        ..solidcraft_cadmpeg::ImportOptions::new(name)
    }
}

/// `file`'s name without its folders.
fn file_name(file: &str) -> String {
    std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string())
}

/// `name`'s extension, lower case.
fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// `imported` as an import kept as B-rep records, with what cadmpeg could not bring over.
fn records_read(imported: solidcraft_cadmpeg::Imported) -> RecordsRead {
    RecordsRead {
        freecad: imported.format == solidcraft_cadmpeg::Format::FreeCad,
        records: imported.records,
        warnings: imported.warnings,
        preprocessor: String::new(),
        description: String::new(),
    }
}

/// Read a FreeCAD or Rhino file (`file` is its name) into an import kept as B-rep records,
/// with what cadmpeg could not bring over, and whether its contents are a FreeCAD design: the
/// contents say which of the two it is (a Rhino file can be called `.FCStd`), the name only where
/// they do not. Panics inside cadmpeg or the reader become errors.
pub fn native_cad_records(bytes: &[u8], file: &str) -> Result<RecordsRead, String> {
    use solidcraft_cadmpeg::Format;
    let name = file_name(file);
    let ext = extension(&name);
    if !NATIVE_CAD_EXTS.contains(&ext.as_str()) {
        return Err(format!("{name}: not supported (FreeCAD .FCStd and Rhino .3dm only)"));
    }
    let format = match solidcraft_cadmpeg::detect(bytes) {
        Some(f @ (Format::FreeCad | Format::Rhino)) => f,
        _ if ext == "fcstd" => Format::FreeCad,
        _ => Format::Rhino,
    };
    solidcraft_cadmpeg::import(bytes, format, &cadmpeg_options(&name)).map(records_read).map_err(|e| e.to_string())
}

/// Read a STEP file (`file` is its name) with cadmpeg's STEP decoder into an import kept as
/// B-rep records, as FreeCAD and Rhino files are read: an alternative to SolidCraft's own STEP
/// reader, chosen by the caller ([`crate::StepReader`]), to compare the two. The program that wrote
/// it is named from its header as SolidCraft's own reader names it. Panics inside cadmpeg or the
/// reader become errors.
pub fn cadmpeg_step_records(bytes: &[u8], file: &str) -> Result<RecordsRead, String> {
    let name = file_name(file);
    solidcraft_kernel::guard("cadmpeg STEP import", || step_records(&name, bytes).map_err(solidcraft_kernel::KernelError::Invalid)).map_err(|e| {
        match e {
            solidcraft_kernel::KernelError::Invalid(m) => m,
            e => e.to_string(),
        }
    })
}

/// A STEP file (`name`) read by cadmpeg's STEP decoder into an import kept as records.
fn step_records(name: &str, bytes: &[u8]) -> Result<RecordsRead, String> {
    if !matches!(extension(name).as_str(), "step" | "stp") {
        return Err(format!("{name}: not a STEP file (.step or .stp)"));
    }
    let limit = cadmpeg_limit();
    crate::limits::check(crate::limits::Kind::Step, bytes.len() as u64).map_err(|e| format!("{name}: {e}"))?;
    let prepared = normalize_step_file_schema(bytes);
    let producer = step_producer(&prepared);
    let (records, warnings) = solidcraft_cadmpeg::staged::step_records(name, &prepared, &producer.system, limit)?;
    Ok(RecordsRead { records, warnings, freecad: false, preprocessor: producer.preprocessor, description: producer.description })
}

/// Read an IGES file (`file` is its name) with cadmpeg's IGES decoder into an import kept as
/// B-rep records, as a STEP file is read with [`cadmpeg_step_records`]: the alternative to
/// SolidCraft's own IGES reader, chosen by the caller ([`crate::StepReader`]). Panics inside
/// cadmpeg or the reader become errors.
pub fn cadmpeg_iges_records(bytes: &[u8], file: &str) -> Result<RecordsRead, String> {
    let name = file_name(file);
    if !matches!(extension(&name).as_str(), "igs" | "iges") {
        return Err(format!("{name}: not an IGES file (.igs or .iges)"));
    }
    solidcraft_cadmpeg::import(bytes, solidcraft_cadmpeg::Format::Iges, &cadmpeg_options(&name)).map(records_read).map_err(|e| e.to_string())
}

/// A FreeCAD file's design history rebuilt as features (sketches, Pad and Pocket, Revolution and
/// Groove, Fillet and Chamfer), checked against the file's own solids: each rebuilt body has the
/// volume and extent of one of them. The error says why the history was not rebuilt; the file's
/// solids then import as before ([`native_cad_to_step`], or [`native_cad_records`] with the
/// cadmpeg reader). Rhino files carry no such history.
pub fn native_cad_design(bytes: &[u8], file: &str) -> Result<NativeDesign, String> {
    let name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    let design = solidcraft_kernel::guard("cadmpeg design", || convert::design(&name, bytes).map_err(solidcraft_kernel::KernelError::Invalid))
        .map_err(|e| match e {
            solidcraft_kernel::KernelError::Invalid(m) => m,
            e => e.to_string(),
        })?;
    let rebuilt = design::evaluate(&design.doc)?;
    let file_solids = crate::step_import_feature(bytes, file).map_err(|e| e.to_string())?;
    let skip = match &file_solids.kind {
        solidcraft_doc::FeatureKind::Import { skip, .. } => skip.clone(),
        _ => Vec::new(),
    };
    let theirs: Vec<_> = file_solids.import.bodies.iter().zip(0u64..).filter(|(_, i)| !skip.contains(i)).map(|(b, _)| b.body.clone()).collect();
    design::check_against(&rebuilt, &theirs)?;
    Ok(design)
}

/// A FreeCAD file's sketches alone, as [`native_cad_design`] makes them, for a file whose history
/// is not rebuilt: its solids come in as an Import feature and these sketches beside them. A
/// sketch that cannot be read is left out with a warning; an error when none can be.
pub fn native_cad_sketches(bytes: &[u8], file: &str) -> Result<NativeDesign, String> {
    let name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    solidcraft_kernel::guard("cadmpeg sketches", || convert::sketches(&name, bytes).map_err(solidcraft_kernel::KernelError::Invalid)).map_err(|e| {
        match e {
            solidcraft_kernel::KernelError::Invalid(m) => m,
            e => e.to_string(),
        }
    })
}

mod design;
pub use design::NativeDesign;

mod usd;
pub use usd::{USD_EXTS, is_usd_path};

mod cadir_out;
mod cadir_physics;
mod cadir_textures;
mod export;

/// What the design's view hides, for an export that writes it: bodies by their world name
/// (hidden themselves, by a folder or by a placement above them) and placements by their path
/// (hidden themselves).
#[derive(Clone, Debug, Default)]
pub struct Hidden {
    pub bodies: std::collections::BTreeSet<String>,
    pub placements: Vec<Vec<u64>>,
}

/// The choices of an export through cadmpeg beyond its bodies, file and quality.
#[derive(Clone, Debug, Default)]
pub struct CadmpegOptions {
    /// What the design's view hides, written hidden.
    pub hidden: Hidden,
    /// OpenUSD: the joints, grounding and each component's mass written as physics.
    pub physics: bool,
    /// OpenUSD: the image textures a render setup gives bodies, written into a `.usdz` package.
    pub surfaces: Vec<SurfacePlan>,
    /// OpenUSD: the pictures shown on the model (decals), written into a `.usdz` package.
    pub decals: Vec<DecalPlan>,
    /// OpenUSD: the optics a render setup gives bodies (glass).
    pub optics: Vec<OpticsPlan>,
    /// OpenUSD: each body as its mesh alone, without its exact shape (B-rep), for a file a
    /// viewer or a game engine shows rather than a CAD program edits.
    pub meshes_only: bool,
}

/// The optics a render setup gives one placement of a body: a dielectric (glass) of index `ior`
/// absorbing `absorption_per_mm` (red, green, blue, per mm) inside, its surface a thin sheet or
/// the boundary of a closed volume.
#[derive(Clone, Debug, PartialEq)]
pub struct OpticsPlan {
    /// The render setup's name.
    pub setup: String,
    /// The body as the design holds it: its definition name and the component holding it (0:
    /// the design itself). An export with the design's components matches these and `path`.
    pub definition: String,
    pub component: u64,
    /// The placement bound: its occurrence path from the design (empty for a body of the design
    /// itself).
    pub path: Vec<u64>,
    /// The body's world name, which an export of bodies where the design shows them (no
    /// components) matches.
    pub world: String,
    /// The index of refraction.
    pub ior: f64,
    /// How much of red, green and blue the inside absorbs, per mm.
    pub absorption_per_mm: [f64; 3],
    /// The surface is a thin sheet, not the boundary of a closed volume.
    pub thin_sheet: bool,
}

/// A picture shown on the model: its image on a quad.
#[derive(Clone, Debug)]
pub struct DecalPlan {
    pub name: String,
    /// The component it belongs to (0: the design itself).
    pub component: u64,
    /// Its corners (bottom-left, bottom-right, top-right, top-left) in its component's frame and
    /// in the world, mm.
    pub local: [[f64; 3]; 4],
    pub world: [[f64; 3]; 4],
    /// Its PNG or JPEG image, and the image's SHA-256 (hex), naming the file it is written as.
    pub image: SurfaceMap,
}

/// One image map of a [`SurfacePlan`]: its SHA-256 (hex), naming the file it is written as, and its
/// PNG or JPEG bytes.
#[derive(Clone, Debug)]
pub struct SurfaceMap {
    pub sha256: String,
    pub bytes: std::sync::Arc<[u8]>,
}

/// The image maps a render setup gives one placement of a body: the textures of the body's look
/// for an OpenUSD export.
#[derive(Clone, Debug)]
pub struct SurfacePlan {
    /// The render setup's name.
    pub setup: String,
    /// The body as the design holds it: its definition name and component.
    pub definition: String,
    pub component: u64,
    /// The placement bound (empty for a body of the design itself) and the body's world name.
    pub path: Vec<u64>,
    pub world: String,
    /// The projection, in the body's definition frame (mm): a point `p` is at
    /// `((p − origin)·u / |u|², (p − origin)·v / |v|²)` in the images, repeating.
    pub origin: [f64; 3],
    pub u: [f64; 3],
    pub v: [f64; 3],
    /// The image's v runs the other way (the built-in surfaces' images are stored so).
    pub flip_v: bool,
    /// How strongly the normal map tilts the surface, 0 to 1.
    pub normal_strength: f64,
    pub base_color: Option<SurfaceMap>,
    pub normal: Option<SurfaceMap>,
    pub roughness: Option<SurfaceMap>,
    pub metallic: Option<SurfaceMap>,
}

impl CadmpegOptions {
    /// Whether an export of `bodies` (all when empty) of `doc` writes the physics
    /// [`Self::physics`] asks for: only the whole design, with its components, each placed
    /// rigidly. Otherwise each body is written where the world shows it, without physics.
    pub fn physics_fits(doc: &solidcraft_doc::Document, bodies: &[String]) -> bool {
        bodies.is_empty() && !doc.occurrences.is_empty() && doc.occurrences.iter().all(|o| solidcraft_doc::is_placement(&o.transform))
    }
}
pub(crate) use export::FREECAD_REFUSED;

/// The bodies of `world` (the design's model placed in the world; all of them when `bodies` is
/// empty) as a `format` file called `file`, written by cadmpeg: OpenUSD ([`crate::Format::Usd`],
/// the extension picking the encoding), Rhino ([`crate::Format::Rhino`]), or STEP and IGES
/// ([`crate::Format::Step`], [`crate::Format::Iges`]: SolidCraft's own writers are the default; this is
/// the choice of writing them with cadmpeg); FreeCAD is refused,
/// as cadmpeg cannot write a new FreeCAD file yet. With no bodies chosen, a design with components
/// keeps them where the format holds them: `model`, the model before placing, holds each
/// component's bodies. `options` says what else is written. Meshes are made at `quality`. Returns
/// the file's bytes and what it could not carry (`export` says what each format leaves out).
/// Panics inside cadmpeg become errors.
#[allow(clippy::too_many_arguments)]
pub fn cadmpeg_export(
    doc: &solidcraft_doc::Document,
    model: &solidcraft_doc::ModelState,
    world: &solidcraft_doc::ModelState,
    bodies: &[String],
    options: &CadmpegOptions,
    file: &str,
    quality: crate::MeshQuality,
    format: crate::Format,
) -> Result<(Vec<u8>, Vec<String>), String> {
    solidcraft_kernel::guard("cadmpeg export", || {
        export::from_design(doc, model, world, bodies, options, file, quality, format).map_err(solidcraft_kernel::KernelError::Invalid)
    })
    .map_err(|e| match e {
        solidcraft_kernel::KernelError::Invalid(m) => m,
        e => e.to_string(),
    })
}

/// [`cadmpeg_export`] as OpenUSD: `.usda` text, `.usdc` or `.usd` binary, or a `.usdz` package.
pub fn usd_from_design(
    doc: &solidcraft_doc::Document,
    model: &solidcraft_doc::ModelState,
    world: &solidcraft_doc::ModelState,
    bodies: &[String],
    options: &CadmpegOptions,
    file: &str,
    quality: crate::MeshQuality,
) -> Result<(Vec<u8>, Vec<String>), String> {
    cadmpeg_export(doc, model, world, bodies, options, file, quality, crate::Format::Usd)
}

/// An OpenUSD file (`file` is its name) read for an import of its exact geometry, kept as records
/// as a FreeCAD or Rhino file's are ([`native_cad_records`]): each B-rep (a `BrepArray`'s solids
/// and shells) a B-rep record, each mesh with no B-rep beside it a mesh
/// record, the prim tree the product tree, and the materials' colours (sRGB) the bodies'. A mesh
/// that only shows a B-rep (its fallback) is read only in place of a B-rep that cannot be. Also returns what cadmpeg
/// could not bring over, and whether the file says Y is up (OpenUSD's default when it says
/// nothing). Panics inside cadmpeg or the reader become errors.
pub fn usd_records(bytes: &[u8], file: &str) -> Result<(solidcraft_kernel::ImportRecords, Vec<String>, bool), String> {
    let name = file_name(file);
    crate::limits::check(crate::limits::Kind::Step, bytes.len() as u64).map_err(|e| format!("{name}: {e}"))?;
    let imported = solidcraft_cadmpeg::import(bytes, solidcraft_cadmpeg::Format::Usd, &cadmpeg_options(&name)).map_err(|e| e.to_string())?;
    Ok((imported.records, imported.warnings, imported.y_up))
}

/// An OpenUSD file (`file` is its name) read for a mesh import: each mesh a mesh body, the prim
/// tree a component plan and the materials the bodies' looks, as a glTF file is read
/// ([`crate::read_gltf`]); and whether the file says Y is up. Panics inside cadmpeg become errors.
pub fn read_usd(bytes: &[u8], file: &str) -> crate::Result<(crate::GltfImport, bool)> {
    solidcraft_kernel::guard("cadmpeg USD import", || usd::read(bytes, file).map_err(solidcraft_kernel::KernelError::Invalid)).map_err(|e| match e {
        solidcraft_kernel::KernelError::Invalid(m) => crate::IoError::Invalid(m),
        e => crate::IoError::Invalid(e.to_string()),
    })
}

pub(crate) use convert::step_route::hidden_items;
pub use convert::step_route::native_cad_to_step;

mod convert {
    use cadmpeg_core::decode::WorkBudget;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::eval::{admission::EvaluationAdmission, finite_or_refusal, model_curve_point_by_id};
    use cadmpeg_ir::index::ModelIndex;

    /// The codecs a FreeCAD or Rhino file is read with (cadmpeg codec ids).
    const ACCEPTED: [&str; 2] = ["fcstd", "rhino"];

    pub(super) mod step_route;

    /// The design history of a FreeCAD file (`name`), rebuilt.
    pub(super) fn design(name: &str, bytes: &[u8]) -> Result<super::NativeDesign, String> {
        let (ir, arenas) = read_design(name, bytes)?;
        let index = std::cell::OnceCell::new();
        let work = WorkBudget::new(EDGE_WORK);
        let edge_point = |id: &str| edge_point(&ir, index.get_or_init(|| ModelIndex::build(&ir)), &work, id);
        super::design::rebuild(&arenas, &edge_point)
    }

    /// The sketches of a FreeCAD file (`name`) alone.
    pub(super) fn sketches(name: &str, bytes: &[u8]) -> Result<super::NativeDesign, String> {
        let (_, arenas) = read_design(name, bytes)?;
        super::design::sketches(&arenas)
    }

    /// A FreeCAD file (`name`) decoded at full depth, with its design arenas and placements.
    fn read_design(name: &str, bytes: &[u8]) -> Result<(CadIr, super::design::Arenas), String> {
        let ext = super::extension(name);
        let (format, decoded) = solidcraft_cadmpeg::staged::decode(name, &ext, bytes, &ACCEPTED, super::cadmpeg_limit())?;
        if format != "fcstd" {
            return Err(format!("{format} files carry no feature history to rebuild"));
        }
        let (ir, _, _) = decoded.into_parts();
        let mut arenas = super::design::Arenas::of(&ir.model)?;
        // Each object's placement, from cadmpeg's record of FreeCAD's attachments.
        for r in ir.native.namespace("fcstd").and_then(|n| n.arenas().get("attachments")).into_iter().flatten() {
            let object = r.field("object").and_then(|o| o.as_str().and_then(|o| o.rsplit_once('#')).map(|(_, n)| n.to_string()));
            let placement = r.field("placement").and_then(|m| serde_json::from_value::<super::design::Mat4>(m).ok());
            if let (Some(object), Some(m)) = (object, placement)
                && m.iter().flatten().all(|v| v.is_finite())
            {
                arenas.placements.insert(object, m);
            }
        }
        // The origin axes patterns name: an `App::Line` runs along its placement's first column.
        let native = ir.native.namespace("fcstd").map(|n| n.arenas());
        let object_name = |v: &serde_json::Value| v.as_str().and_then(|o| o.rsplit_once('#')).map(|(_, n)| n.to_string());
        let lines: std::collections::HashSet<String> = native
            .and_then(|a| a.get("objects"))
            .into_iter()
            .flatten()
            .filter(|r| r.field("type_name").is_some_and(|t| t == "App::Line"))
            .filter_map(|r| r.field("name").and_then(|n| n.as_str().map(str::to_string)))
            .collect();
        for r in native.and_then(|a| a.get("properties")).into_iter().flatten() {
            if !r.field("name").is_some_and(|n| n == "Direction" || n == "Axis") {
                continue;
            }
            let (Some(owner), Some(links)) = (r.field("owner").as_ref().and_then(object_name), r.field("links")) else { continue };
            let Some([link]) = links.as_array().map(Vec::as_slice) else { continue };
            let whole = link.get("subelements").and_then(|s| s.as_array()).is_none_or(|s| s.iter().all(|e| e.as_str().is_none_or(str::is_empty)));
            let Some(line) = link.get("object").and_then(object_name).filter(|l| whole && lines.contains(l)) else { continue };
            if let Some(m) = arenas.placements.get(&line) {
                let at = solidcraft_kernel::api::record::Vec3::new(m[0][3], m[1][3], m[2][3]);
                let along = solidcraft_kernel::api::record::Vec3::new(m[0][0], m[1][0], m[2][0]);
                arenas.pattern_axes.insert(owner, (at, along));
            }
        }
        Ok((ir, arenas))
    }

    /// Curve evaluation steps spent placing fillet and chamfer edges, at most.
    const EDGE_WORK: usize = 1 << 22;

    /// A point on model edge `id`: its carrier at the middle of its range.
    fn edge_point(ir: &CadIr, index: &ModelIndex<'_>, work: &WorkBudget, id: &str) -> Option<solidcraft_kernel::api::record::Vec3> {
        let edge = ir.model.edges.iter().find(|e| e.id.as_str() == id)?;
        let curve = edge.carrier.curve()?;
        let [a, b] = edge.param_range()?.get();
        let t = 0.5 * (a + b);
        let p =
            finite_or_refusal(EvaluationAdmission::Standard.within_work_slice(work, |adm| model_curve_point_by_id(adm, index, curve, t))).ok()??;
        Some(solidcraft_kernel::api::record::Vec3::new(p.x, p.y, p.z))
    }
}

#[cfg(test)]
mod tests;
