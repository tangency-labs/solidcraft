//! Other CAD formats read through [cadmpeg](https://github.com/cadmpeg/cadmpeg): FreeCAD
//! `.FCStd` and Creo `.prt`/`.asm` files are read, and Rhino `.3dm` and OpenUSD files read and written
//! ([`usd`], [`cadmpeg_export`]); STEP and IGES files are read when the cadmpeg reader is
//! chosen ([`cadmpeg_step_records`], [`cadmpeg_iges_records`]) and written through it. cadmpeg decodes the file into its neutral model (CADIR). By default
//! cadmpeg's STEP writer restates that as STEP, which the Import feature then reads and keeps like
//! any STEP file ([`native_cad_to_step`]); with [`crate::StepReader::Cadmpeg`] (the Preferences
//! switch "Import with cadmpeg", off by default) the model is read straight into B-rep records
//! ([`native_cad_records`]) and the Import feature keeps those records, with no STEP text in between.
//!
//! Only the codecs SolidCraft reads with are compiled in (cadmpeg-registry's `creo`, `fcstd`,
//! `iges`, `rhino`, `step` and `usd` features alone). cadmpeg's other codecs for commercial formats,
//! and its `sat` codec (a ShapeManager stream decoder that reads ACIS as one dialect), are not built.
//!
//! A Creo file always takes the records route ([`native_cad_records`]): an assembly's parts are
//! files of their own, read from the assembly's folder where there is one (not in the browser),
//! and placed as the assembly places them. Creo saves each version as its own file (`part.prt.3`):
//! the version is not part of the extension ([`cad_extension`]).
//!
//! Every file is decoded, and every model read into records, by `crates/cadmpeg`
//! ([`solidcraft_cadmpeg::import`], and `solidcraft_cadmpeg::staged` for the routes that have not
//! moved behind its API yet); this module chooses the format and keeps what the Import feature
//! needs. An export writes the design into cadmpeg's model directly (`cadir_out`) and cadmpeg's
//! writer writes the file (`export`). A cadmpeg-based STEP reader could be added here later and chosen by a setting, to
//! compare with our own STEP reader, without changing that reader.

/// File extensions read through cadmpeg (lower case).
pub const NATIVE_CAD_EXTS: [&str; 4] = ["fcstd", "3dm", "prt", "asm"];

/// Creo's extensions (lower case): a part and an assembly.
const CREO_EXTS: [&str; 2] = ["prt", "asm"];

/// A file name's extension, lower case, as a format is chosen by it: a Creo version number after
/// it (`part.prt.3`, `top.ASM.12`) is not the extension, and a STEP file packed with GZip has both
/// its endings (`part.step.gz` is `step.gz`). `None` without one.
pub fn cad_extension(path: &str) -> Option<String> {
    let path = std::path::Path::new(path);
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let inner = || Some(std::path::Path::new(path.file_stem()?).extension()?.to_str()?.to_ascii_lowercase());
    if !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_digit()) {
        let inner = inner()?;
        if CREO_EXTS.contains(&inner.as_str()) {
            return Some(inner);
        }
    }
    if ext == "gz"
        && let Some(inner) = inner().filter(|e| matches!(e.as_str(), "step" | "stp"))
    {
        return Some(format!("{inner}.gz"));
    }
    Some(ext)
}

/// `file` without a Creo version number after its extension: `part.prt.3` is `part.prt`; any
/// other name is itself.
pub fn creo_unversioned(file: &str) -> String {
    match file.rsplit_once('.') {
        Some((rest, version)) if !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit()) && is_creo_path(rest) => rest.to_string(),
        _ => file.to_string(),
    }
}

/// What a file dialog with wildcards lists for the extension `ext`, given as a pattern after `*.`:
/// itself, and for a Creo one each version of a file too (`prt.1*` to `prt.9*`: `part.prt.12`). A
/// version starts with a digit, so `part.prt.bak` is not listed.
pub fn dialog_patterns(ext: &str) -> Vec<String> {
    let versions = 1..=if CREO_EXTS.contains(&ext) { 9 } else { 0 };
    std::iter::once(ext.to_string()).chain(versions.map(|digit| format!("{ext}.{digit}*"))).collect()
}

/// [`dialog_patterns`] for a dialog without wildcards (a browser's): the extension, and for a Creo
/// one its first 99 versions (`prt.1` to `prt.99`). Later ones are under the dialog's "All files".
pub fn dialog_extensions(ext: &str) -> Vec<String> {
    let versions = 1..=if CREO_EXTS.contains(&ext) { 99 } else { 0 };
    std::iter::once(ext.to_string()).chain(versions.map(|version| format!("{ext}.{version}"))).collect()
}

/// [`dialog_patterns`] for a dialog that goes by a name's last extension alone (macOS's): the
/// extension, and for a Creo one its first 99 versions, which is all such a dialog sees of
/// `part.prt.12`, as `gz` is all it sees of `part.step.gz`. It matches other files ending in such
/// a number too, and macOS's panel matches folders, so the app gives that panel no list holding
/// them.
pub fn dialog_last_extensions(ext: &str) -> Vec<String> {
    let ext = ext.rsplit('.').next().unwrap_or(ext);
    let versions = 1..=if CREO_EXTS.contains(&ext) { 99 } else { 0 };
    std::iter::once(ext.to_string()).chain(versions.map(|version: u32| version.to_string())).collect()
}

/// Is this a FreeCAD, Rhino or Creo file name (any case, a Creo version number allowed)?
pub fn is_native_cad_path(path: &str) -> bool {
    cad_extension(path).is_some_and(|e| NATIVE_CAD_EXTS.contains(&e.as_str()))
}

/// Is this a Creo part or assembly file name (`.prt`, `.asm`, any case, a version number allowed)?
pub fn is_creo_path(path: &str) -> bool {
    cad_extension(path).is_some_and(|e| CREO_EXTS.contains(&e.as_str()))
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
    /// The bodies of `records`, by their place there, that are not to be built
    /// ([`solidcraft_cadmpeg::Imported::unbuilt`]).
    pub unbuilt: Vec<usize>,
    /// The shapes a FreeCAD file hides that were left out.
    pub left_out: crate::LeftOut,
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
/// what a read of the whole file with SolidCraft's reader gives. cadmpeg's STEP decoder (0.7.0)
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
/// caps: the import limit ("File size limits").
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

/// `name`'s extension, lower case ([`cad_extension`]: a Creo version number is not it).
fn extension(name: &str) -> String {
    cad_extension(name).unwrap_or_default()
}

/// `imported` as an import kept as B-rep records, with what cadmpeg could not bring over.
fn records_read(imported: solidcraft_cadmpeg::Imported) -> RecordsRead {
    RecordsRead {
        records: imported.records,
        unbuilt: imported.unbuilt,
        left_out: imported.left_out,
        warnings: imported.warnings,
        preprocessor: String::new(),
        description: String::new(),
    }
}

/// Read a FreeCAD, Rhino or Creo file (`file` is its name; its path, for a Creo assembly whose
/// parts are read from beside it) into an import kept as B-rep records, with what cadmpeg could
/// not bring over: the contents say which format it is (a Rhino file can be called `.FCStd`), the
/// name only where they do not. Panics inside cadmpeg or the reader become errors.
pub fn native_cad_records(bytes: &[u8], file: &str) -> Result<RecordsRead, String> {
    native_cad_records_with(bytes, file, crate::HiddenShapes::default())
}

/// [`native_cad_records`], with the shapes a FreeCAD file hides as `hidden` asks.
pub(crate) fn native_cad_records_with(bytes: &[u8], file: &str, hidden: crate::HiddenShapes) -> Result<RecordsRead, String> {
    use solidcraft_cadmpeg::Format;
    let name = creo_unversioned(&file_name(file));
    let ext = extension(&name);
    if !NATIVE_CAD_EXTS.contains(&ext.as_str()) {
        return Err(format!("{name}: not supported (FreeCAD .FCStd, Rhino .3dm and Creo .prt and .asm only)"));
    }
    let detected = solidcraft_cadmpeg::detect(bytes);
    let format = match detected {
        Some(f @ (Format::FreeCad | Format::Rhino | Format::Creo)) => f,
        _ if ext == "fcstd" => Format::FreeCad,
        _ if CREO_EXTS.contains(&ext.as_str()) => Format::Creo,
        _ => Format::Rhino,
    };
    let options = solidcraft_cadmpeg::ImportOptions { siblings: creo_siblings(file), hidden, ..cadmpeg_options(&name) };
    solidcraft_cadmpeg::import(bytes, format, &options).map(records_read).map_err(|e| {
        // Other programs save parts and assemblies under the same extensions.
        if format == Format::Creo && detected.is_none() {
            format!("{name}: not a Creo file, though it is named like one")
        } else {
            crate::limits::import_error(e)
        }
    })
}

/// Where a Creo assembly at `file` reads the parts it places: the files in its folder, matched by
/// the model name the assembly stores and the extension, any case, the highest version where
/// Creo kept several (`bracket.prt.3` over `bracket.prt.2` and `bracket.prt`). The name comes
/// from the file being read, so it is only compared with the names the folder lists, never joined
/// onto a path. Each file is read under the import limit and, as the assembly itself is, within
/// the folders the caller may read ([`crate::vfs`]). `None` without a folder, and in the browser,
/// which has none.
fn creo_siblings(file: &str) -> Option<solidcraft_cadmpeg::Siblings> {
    let dir = creo_folder(file).filter(|dir| dir.is_dir() && dir.to_str().is_some_and(|d| crate::vfs::check(d).is_ok()))?;
    Some(solidcraft_cadmpeg::Siblings(std::sync::Arc::new(move |object: &str, ext: &str| {
        let object = object.to_ascii_lowercase();
        let exts: &[&str] = if ext.is_empty() { &CREO_EXTS } else { &[ext] };
        let mut best: Option<(u64, std::path::PathBuf, String)> = None;
        for entry in std::fs::read_dir(&dir).ok()?.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let unversioned = creo_unversioned(&name);
            let version = if unversioned.len() < name.len() { name.get(unversioned.len() + 1..)?.parse::<u64>().unwrap_or(0) } else { 0 };
            let Some((stem, e)) = unversioned.rsplit_once('.') else { continue };
            if stem.to_ascii_lowercase() != object || !exts.iter().any(|x| e.eq_ignore_ascii_case(x)) {
                continue;
            }
            if best.as_ref().is_none_or(|(v, ..)| version > *v) {
                best = Some((version, entry.path(), name));
            }
        }
        let (_, path, name) = best?;
        Some((name, crate::vfs::read(path.to_str()?, usize::try_from(cadmpeg_limit()).unwrap_or(usize::MAX)).ok()?))
    })))
}

/// The folder of the Creo assembly at `file`: the current one for a bare name (`top.asm`), as the
/// assembly itself is opened from there. `None` in the browser, where a name has no folder.
fn creo_folder(file: &str) -> Option<std::path::PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let dir = std::path::Path::new(file).parent()?;
    Some(if dir.as_os_str().is_empty() { std::path::PathBuf::from(".") } else { dir.to_path_buf() })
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
    let (records, warnings) =
        solidcraft_cadmpeg::staged::step_records(name, &prepared, &producer.system, limit).map_err(crate::limits::import_error)?;
    Ok(RecordsRead {
        records,
        warnings,
        unbuilt: Vec::new(),
        left_out: crate::LeftOut::default(),
        preprocessor: producer.preprocessor,
        description: producer.description,
    })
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
    solidcraft_cadmpeg::import(bytes, solidcraft_cadmpeg::Format::Iges, &cadmpeg_options(&name))
        .map(records_read)
        .map_err(crate::limits::import_error)
}

/// A FreeCAD file's design history, read from the file once for all that is made of it: the rebuild
/// as features and, where that fails, the sketches alone. Reading it takes a large part of the time
/// a large file's import does.
pub struct NativeHistory {
    /// The history; an error when the design cannot be read, and for a Rhino file, which has none.
    read: Result<solidcraft_cadmpeg::DesignHistory, String>,
    /// [`NativeHistory::design`] has run, and let go of shapes that it would need again.
    rebuilt: bool,
}

/// A FreeCAD file's sketches alone ([`NativeHistory::into_sketches`]).
pub struct NativeSketches {
    /// The sketches, as the rebuild makes them. A sketch that cannot be read is left out with a
    /// warning; an error when none can be.
    pub read: Result<NativeDesign, String>,
    /// The design was read and holds no solid or surface, only sketches or other edges (#26882): a
    /// solids import finds nothing to build, and the sketches are what there is.
    pub alone: bool,
}

/// What `f` makes of a FreeCAD file's design, a panic inside cadmpeg an error.
fn guarded<T>(what: &'static str, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    solidcraft_kernel::guard(what, || f().map_err(solidcraft_kernel::KernelError::Invalid)).map_err(|e| match e {
        solidcraft_kernel::KernelError::Invalid(m) => m,
        e => e.to_string(),
    })
}

/// Read the design history of the FreeCAD file `file`.
pub fn native_cad_history(bytes: &[u8], file: &str) -> NativeHistory {
    let _span = solidcraft_profile::span("import", "native_cad_history");
    let name = file_name(file);
    NativeHistory { read: guarded("cadmpeg design", || convert::history(&name, bytes)), rebuilt: false }
}

impl NativeHistory {
    /// The history of `file` (`bytes`) rebuilt as features (sketches, Pad and Pocket, Revolution
    /// and Groove, Fillet and Chamfer), checked against the file's own solids: each rebuilt body
    /// has the volume and extent of one of them. The error says why the history was not rebuilt;
    /// the file's solids then import as before ([`native_cad_to_step`], or [`native_cad_records`]
    /// with the cadmpeg reader). Rhino files carry no such history. The shapes the file stores for
    /// the states of its design are let go of here, before its solids are read, so this runs once: a
    /// second call is an error.
    pub fn design(&mut self, bytes: &[u8], file: &str) -> Result<NativeDesign, String> {
        let history = self.read.as_mut().map_err(|e| e.clone())?;
        if std::mem::replace(&mut self.rebuilt, true) {
            return Err("the design history was already rebuilt from this reading".into());
        }
        let design = guarded("cadmpeg design", || design::rebuild(history, &file_name(file)));
        history.stored = Default::default();
        let mut design = design?;
        // The file's drawings do not come in, whether its history is rebuilt or not. First: the window
        // names only the first warning, and this one says that something is missing.
        design.warnings.splice(0..0, history.drawings_note.clone());
        let rebuilt = design::evaluate(&design.doc)?;
        let solids = |hidden| {
            let (solids, left_out) =
                crate::formats::freecad::restated(bytes, file, crate::StepNames::default(), hidden, Default::default()).map_err(|e| e.to_string())?;
            let skip = match &solids.kind {
                solidcraft_doc::FeatureKind::Import { skip, .. } => skip.clone(),
                _ => Vec::new(),
            };
            let left_in = solids.import.bodies.iter().zip(0u64..).filter(|(_, i)| hidden == crate::HiddenShapes::Include || !skip.contains(i));
            Ok::<_, String>((left_in.map(|(b, _)| b.body.clone()).collect::<Vec<_>>(), left_out))
        };
        let (shown, left_out) = solids(crate::HiddenShapes::LeaveOut)?;
        let Err(why) = design::check_against(&rebuilt, &shown) else { return Ok(design) };
        // The rebuild shows an object that only `Document.xml` hides: such a file's history is
        // checked against all it holds, as before those were told apart.
        let by_document = left_out.shapes > 0 && left_out.by_document == left_out.shapes;
        if by_document && rebuilt.len() == shown.len() + left_out.shapes {
            design::check_against(&rebuilt, &solids(crate::HiddenShapes::Include)?.0).map_err(|_| why)?;
            return Ok(design);
        }
        Err(why)
    }

    /// The file's sketches, for a file whose history is not rebuilt: its solids come in as an
    /// Import feature and these sketches beside them, or alone.
    pub fn into_sketches(self) -> NativeSketches {
        let alone = self.read.as_ref().is_ok_and(|h| h.faces == 0);
        NativeSketches { read: self.read.and_then(|h| guarded("cadmpeg sketches", || design::sketches(&h))), alone }
    }
}

/// A FreeCAD file's history rebuilt as features ([`NativeHistory::design`]).
pub fn native_cad_design(bytes: &[u8], file: &str) -> Result<NativeDesign, String> {
    native_cad_history(bytes, file).design(bytes, file)
}

/// A FreeCAD file's sketches alone ([`NativeHistory::into_sketches`]).
pub fn native_cad_sketches(bytes: &[u8], file: &str) -> Result<NativeDesign, String> {
    native_cad_history(bytes, file).into_sketches().read
}

/// The sketches of a FreeCAD file that holds no solid or surface ([`NativeSketches::alone`]), for a
/// file whose solids import finds nothing to build: `None` when the file holds a face, or when its
/// design cannot be read (the import's own error then stands); else the sketches, or why none can
/// be read.
pub fn native_cad_shapeless_sketches(bytes: &[u8], file: &str) -> Option<Result<NativeDesign, String>> {
    let sketches = native_cad_history(bytes, file).into_sketches();
    sketches.alone.then_some(sketches.read)
}

mod design;
pub use design::NativeDesign;

mod usd;
pub use usd::{USD_EXTS, is_usd_path};

mod cadir_out;
mod cadir_physics;
pub use cadir_physics::named_origin;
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
    /// OpenUSD: how the physics is written for a simulator.
    pub simulation: Simulation,
    /// OpenUSD: the root prim's name. Default: the design's name.
    pub root_name: Option<String>,
    /// OpenUSD: each placement of a component placed once is named after the component.
    pub component_names: bool,
    /// OpenUSD physics: the named joint origin whose point the link of its placement is written
    /// about (`base_frame`).
    pub base_frame: Option<String>,
    /// OpenUSD: the stage has Y up, the design turned to stand in it, as phone viewers and game
    /// engines have it; Z up, as the design has it, when physics is written.
    pub y_up: bool,
    /// OpenUSD: the colour (sRGB) of a material for each body with no look and no colour, so a
    /// viewer does not show it in a look of its own; `None` writes such a body with no material.
    pub default_colour: Option<[u8; 3]>,
    /// STEP: omit the trailing `:1`, `:2`, ... occurrence index suffix on exported assembly
    /// occurrence names (#31153).
    pub omit_instance_suffix: bool,
}

pub use solidcraft_cadmpeg::{CouplingForm, DecalPlan, OpticsPlan, Simulation, SurfaceMap, SurfacePlan};

impl CadmpegOptions {
    /// Whether an export of `bodies` (all when empty) of `doc` writes the physics
    /// [`Self::physics`] asks for: only the whole design, with its components, each placed
    /// rigidly and the same way in every copy of what holds it. Otherwise each body is written
    /// where the world shows it, without physics.
    pub fn physics_fits(doc: &solidcraft_doc::Document, bodies: &[String]) -> bool {
        bodies.is_empty() && !doc.occurrences.is_empty() && cadir_out::shown_transforms(doc).is_ok()
    }
}

/// The bodies of `world` (the design's model placed in the world; all of them when `bodies` is
/// empty) as a `format` file called `file`, written by cadmpeg: OpenUSD ([`crate::Format::USD`],
/// the extension picking the encoding), Rhino ([`crate::Format::RHINO`]), or STEP and IGES
/// ([`crate::Format::STEP`], [`crate::Format::IGES`]: SolidCraft's own writers are the default; this is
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
    cadmpeg_export(doc, model, world, bodies, options, file, quality, crate::Format::USD)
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
    let imported =
        solidcraft_cadmpeg::import(bytes, solidcraft_cadmpeg::Format::Usd, &cadmpeg_options(&name)).map_err(crate::limits::import_error)?;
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

pub use convert::step_route::native_cad_to_step;
pub(crate) use convert::step_route::{hidden_items, native_cad_restated};

mod convert {
    pub(super) mod step_route;

    /// The design history of a FreeCAD file (`name`), as `crates/cadmpeg` reads it, whether or not
    /// the file's bodies read.
    pub(super) fn history(name: &str, bytes: &[u8]) -> Result<solidcraft_cadmpeg::DesignHistory, String> {
        let format = solidcraft_cadmpeg::detect(bytes).unwrap_or(solidcraft_cadmpeg::Format::FreeCad);
        let options = solidcraft_cadmpeg::ImportOptions { bodies: false, history: true, ..super::cadmpeg_options(name) };
        let imported = solidcraft_cadmpeg::import(bytes, format, &options).map_err(crate::limits::import_error)?;
        imported.history.unwrap_or_else(|| Err(format!("{} files carry no feature history to rebuild", imported.format.info().name.to_lowercase())))
    }
}

#[cfg(test)]
mod tests;
