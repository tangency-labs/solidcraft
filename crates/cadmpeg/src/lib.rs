//! SolidCraft's one boundary to cadmpeg, the codec library that reads the CAD formats SolidCraft
//! does not own (RFC 0021, `docs/rfcs/0021-cadmpeg-boundary.md`): FreeCAD, Rhino, OpenUSD and IGES.
//!
//! [`import`] decodes a file with cadmpeg's registry, reads its neutral model's bodies into B-rep
//! records (through `solidcore-cadir`) and maps its product structure, colours and hidden layers
//! onto SolidCraft's own types: an [`Imported`]. No cadmpeg type is in this crate's API, so a
//! caller never depends on cadmpeg's types, and removing cadmpeg means removing this crate.
//! STEP is not here: `solidcore-step` reads and writes it.
//!
//! Every call is guarded: a panic inside cadmpeg or the kernel is an [`ExchangeError::Internal`].
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod assembly;
mod decode;
mod records;
#[cfg(test)]
mod tests;

/// The size limit [`ImportOptions::new`] sets, and the size cadmpeg's decoding caps are scaled
/// against: the default limit for STEP and the other CAD files read as an Import feature.
pub const DEFAULT_MAX_BYTES: u64 = 512 << 20;

/// A file format read through cadmpeg.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// A FreeCAD document (`.FCStd`).
    FreeCad,
    /// A Rhino model (`.3dm`).
    Rhino,
    /// An OpenUSD layer or package (`.usd`, `.usda`, `.usdc`, `.usdz`).
    Usd,
    /// An IGES file (`.igs`, `.iges`).
    Iges,
}

/// What [`formats`] says about one format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormatInfo {
    pub format: Format,
    /// The format's name, as a user knows it.
    pub name: &'static str,
    /// The file name extensions, lower case, without the dot; the first is the usual one.
    pub extensions: &'static [&'static str],
}

const FREECAD: FormatInfo = FormatInfo { format: Format::FreeCad, name: "FreeCAD", extensions: &["fcstd"] };
const RHINO: FormatInfo = FormatInfo { format: Format::Rhino, name: "Rhino", extensions: &["3dm"] };
const USD: FormatInfo = FormatInfo { format: Format::Usd, name: "OpenUSD", extensions: &["usd", "usda", "usdc", "usdz"] };
const IGES: FormatInfo = FormatInfo { format: Format::Iges, name: "IGES", extensions: &["igs", "iges"] };
const FORMATS: &[FormatInfo] = &[FREECAD, RHINO, USD, IGES];

impl Format {
    /// The format's name and extensions.
    pub fn info(self) -> &'static FormatInfo {
        match self {
            Format::FreeCad => &FREECAD,
            Format::Rhino => &RHINO,
            Format::Usd => &USD,
            Format::Iges => &IGES,
        }
    }

    /// The id of the cadmpeg codec that reads the format.
    fn codec(self) -> &'static str {
        match self {
            Format::FreeCad => "fcstd",
            Format::Rhino => "rhino",
            Format::Usd => "usd",
            Format::Iges => "iges",
        }
    }

    /// The format a cadmpeg codec id reads: `None` for a codec this crate does not offer.
    fn of_codec(id: &str) -> Option<Format> {
        [Format::FreeCad, Format::Rhino, Format::Usd, Format::Iges].into_iter().find(|f| f.codec() == id)
    }
}

/// Every format this crate reads, in a fixed order.
pub fn formats() -> &'static [FormatInfo] {
    FORMATS
}

/// The format `bytes` are, from their contents alone (no file name is consulted): `None` when
/// they are none of [`Format`]'s, a STEP file included.
pub fn detect(bytes: &[u8]) -> Option<Format> {
    solidcraft_kernel::guard("cadmpeg detect", || Ok(decode::contents_format(bytes))).ok().flatten()
}

/// How [`import`] reads a file.
#[derive(Clone, Debug)]
pub struct ImportOptions {
    /// The file's name. Its stem names the import's root product, the whole name starts each
    /// message, and its extension chooses the codec when the contents do not say.
    pub name: String,
    /// The largest file read, in bytes. cadmpeg's decoding caps grow with it.
    pub max_bytes: u64,
    /// Names the program that wrote an IGES file, from the bytes of the file's global section.
    /// [`ImportOptions::new`] reads each field as UTF-8 after the byte-counted fields are split; a
    /// caller that detects the file's text encoding passes its own reading.
    pub iges_system: fn(&[u8]) -> String,
}

impl ImportOptions {
    /// Options for a file called `name`, with the [`DEFAULT_MAX_BYTES`] limit.
    pub fn new(name: impl Into<String>) -> Self {
        ImportOptions { name: name.into(), max_bytes: DEFAULT_MAX_BYTES, iges_system: utf8_iges_system }
    }
}

/// The native system ID of an IGES global section, each field read as UTF-8 only after the
/// byte-counted fields are split: decoding the lines first would change their lengths.
fn utf8_iges_system(global: &[u8]) -> String {
    solidcraft_kernel::iges_native_system_bytes(global, &|field| String::from_utf8_lossy(field).into_owned())
}

/// A file read by [`import`].
#[derive(Clone, Debug)]
pub struct Imported {
    /// The format the file was read as.
    pub format: Format,
    /// The bodies as B-rep records (with their names, colours, placements and visibility; a body
    /// on a hidden layer is hidden), the parts given as triangles alone as mesh records, the
    /// product tree with its placements, and per-body warnings. `system` is the program that
    /// wrote the file.
    pub records: solidcraft_kernel::ImportRecords,
    /// What cadmpeg could not bring over from the file, and what its check of the model found.
    pub warnings: Vec<String>,
    /// The bodies whose B-rep could not be read from the file, each with the reason, and the
    /// OpenUSD bodies the kernel refused that came in as their mesh. A body read here that the
    /// kernel refuses when it builds the records is reported by that build, not here.
    pub refused: Vec<Refused>,
    /// Whether the file says Y is up (an OpenUSD layer, when it does not say Z).
    pub y_up: bool,
}

/// A body whose B-rep was not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// The body's name in the file, else its id there.
    pub body: String,
    /// Why its B-rep was not read.
    pub reason: String,
    /// Whether it came in as the mesh the file shows it with instead.
    pub as_mesh: bool,
}

/// Why a file was not read. Each carries the message, which names the file.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExchangeError {
    /// The file is larger than [`ImportOptions::max_bytes`].
    #[error("{0}")]
    TooLarge(String),
    /// The contents are not the format asked for, or no format cadmpeg reads.
    #[error("{0}")]
    WrongFormat(String),
    /// cadmpeg could not decode the file, or the model it read is invalid.
    #[error("{0}")]
    Unreadable(String),
    /// The file read, but holds no geometry, or no solid that can be imported.
    #[error("{0}")]
    NothingToImport(String),
    /// A panic inside cadmpeg or the kernel, caught.
    #[error("{0}")]
    Internal(String),
}

/// Read `bytes`, a file of `format`, into records ([`Imported`]). The contents decide the codec
/// where they say which format they are, and they must be `format`: a caller that has only a file
/// name asks [`detect`] first. The file name's extension decides only when the contents do not say.
pub fn import(bytes: &[u8], format: Format, options: &ImportOptions) -> Result<Imported, ExchangeError> {
    solidcraft_kernel::guard("cadmpeg import", || Ok(read(bytes, format, options))).unwrap_or_else(|e| Err(ExchangeError::Internal(e.to_string())))
}

fn read(bytes: &[u8], format: Format, options: &ImportOptions) -> Result<Imported, ExchangeError> {
    let path = std::path::Path::new(&options.name);
    let name = path.file_name().map_or_else(|| options.name.clone(), |s| s.to_string_lossy().to_string());
    if bytes.len() as u64 > options.max_bytes {
        return Err(ExchangeError::TooLarge(format!(
            "{name}: the file is {} bytes, more than the limit of {} bytes",
            bytes.len(),
            options.max_bytes
        )));
    }
    let extensions = format.info().extensions;
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).filter(|e| extensions.contains(&e.as_str()));
    let ext = ext.or_else(|| extensions.first().map(|e| e.to_string())).unwrap_or_default();
    // cadmpeg checks each OpenUSD layer's encoding from its first bytes; the extension only
    // decides when they say nothing, and a `.usd` layer is binary unless it says otherwise.
    let ext = if ext == "usd" { String::from("usdc") } else { ext };
    let (mut ir, report, _) = decode::decode(&name, &ext, bytes, format, options.max_bytes)?.into_parts();
    let codec = format.codec();
    let y_up = format == Format::Usd && decode::says_y_up(&ir);
    if format == Format::Usd {
        decode::colours_to_srgb(&mut ir);
    }
    decode::hide_body_members(&mut ir);
    if !report.geometry_transferred() {
        return Err(ExchangeError::NothingToImport(format!("{name}: no geometry could be read from this {codec} file")));
    }
    let mut warnings: Vec<String> = report.losses.iter().map(|l| format!("{}: {}", l.code, l.message)).collect();
    decode::validated(&name, codec, &mut ir, bytes, options.max_bytes, &mut warnings).map_err(ExchangeError::Unreadable)?;

    let product = path.file_stem().map_or_else(|| name.clone(), |s| s.to_string_lossy().to_string());
    // The program that wrote the file, named as SolidCraft's own readers name it.
    let system = match format {
        Format::Iges => (options.iges_system)(&decode::iges_global(&ir)),
        Format::FreeCad => "FreeCAD".into(),
        Format::Rhino => "Rhino".into(),
        Format::Usd => "OpenUSD".into(),
    };
    // A Rhino object's colour is often its layer's default (black), which is not how Rhino
    // shades it; IGES's and OpenUSD's colours are how the part looks. Where OpenUSD gives a
    // B-rep a mesh to show it with, a B-rep that cannot be read comes in as that mesh.
    let shown = format == Format::Usd;
    let (mut records, origins, mut refused) = records::traced_records(&ir, &product, &system, matches!(format, Format::Iges | Format::Usd), shown);
    if records.bodies.is_empty() {
        let why = records.warnings.first().map(|w| format!(" ({w})")).unwrap_or_default();
        return Err(ExchangeError::NothingToImport(format!("{name}: this {codec} file has no solids that can be imported{why}")));
    }
    if shown {
        records = records::meshes_for_refused(&ir, records, &origins, &mut refused);
    }
    Ok(Imported { format, records, warnings, refused, y_up })
}
