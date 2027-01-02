//! SolidCraft's one boundary to cadmpeg, the codec library that reads the CAD formats SolidCraft
//! does not own (RFC 0021, `docs/rfcs/0021-cadmpeg-boundary.md`): FreeCAD, Rhino, OpenUSD, IGES and
//! Creo (parts and assemblies; an assembly's parts are read from the files beside it, [`Siblings`]).
//!
//! [`import`] decodes a file with cadmpeg's registry, reads its neutral model's bodies into B-rep
//! records (through `solidcore-cadir`) and maps its product structure, colours and hidden layers
//! onto SolidCraft's own types: an [`Imported`], which also holds a FreeCAD file's design history
//! and an OpenUSD file's meshes when asked for. No cadmpeg type is in this API, so a caller
//! never depends on cadmpeg's types, and removing cadmpeg means removing this crate. STEP is not
//! one of its formats: `solidcore-step` reads and writes it.
//!
//! [`export`] builds cadmpeg's neutral model from an [`ExportModel`] (what `crates/io` resolves
//! from a design: components, placements, bodies with their looks, physics and textures) and
//! writes the file with cadmpeg's encoder for the format.
//!
//! Every call of this API is guarded: a panic inside cadmpeg or the kernel is an
//! [`ExchangeError::Internal`].
//!
//! The one exception is `staged`, hidden from these docs: what RFC 0021's steps 4 and 5 remove (the
//! STEP-text route for FreeCAD and Rhino files, cadmpeg's STEP reader and writer), so every file
//! is coded in this crate alone. Its callers guard it, and it goes when those routes leave.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod assembly;
mod cadir;
mod copy_names;
mod creo;
mod decode;
mod export_build;
mod export_physics;
#[cfg(test)]
mod export_tests;
mod export_textures;
mod export_write;
mod fcstd_lists;
mod freecad_history;
mod freecad_storeys;
mod records;
#[cfg(test)]
mod tests;
mod usd_joints;
mod usd_meshes;
mod usd_names;
mod validation;

#[doc(hidden)]
pub mod staged;

/// The size limit [`ImportOptions::new`] sets, and the size cadmpeg's decoding caps are scaled
/// against: the default limit for STEP and the other CAD files read as an Import feature.
pub const DEFAULT_MAX_BYTES: u64 = 512 << 20;

/// A row-major 4 × 4 placement matrix of a FreeCAD file's objects.
type Mat4 = [[f64; 4]; 4];

/// A FreeCAD file's design history in wire form (cadmpeg's CADIR 11 design layer): what
/// `crates/io` rebuilds as SolidCraft features.
#[derive(Clone, Debug)]
pub struct DesignHistory {
    /// The features, in history order: the order of the design's containers (a PartDesign body's
    /// features in its order), then any no container lists.
    pub features: Vec<serde_json::Value>,
    /// Each feature's PartDesign body, by feature id: the body's name (its label) and its object
    /// name (what [`DesignHistory::placements`] holds its placement by).
    pub bodies: std::collections::HashMap<String, (String, String)>,
    /// Each feature's FreeCAD type (`PartDesign::Pocket`), by feature id.
    pub types: std::collections::HashMap<String, String>,
    pub sketches: std::collections::HashMap<String, serde_json::Value>,
    pub entities: Vec<serde_json::Value>,
    pub constraints: Vec<serde_json::Value>,
    pub parameters: std::collections::HashMap<String, serde_json::Value>,
    /// Each FreeCAD object's placement (by object name), a row-major 4 × 4 matrix. A body's
    /// features are placed in it; a feature's stored shape is placed by its own.
    pub placements: std::collections::HashMap<String, [[f64; 4]; 4]>,
    /// The origin axis (origin, direction) a LinearPattern's `Direction` or a PolarPattern's
    /// `Axis` names, by pattern object name: cadmpeg (0.6.6 and still 0.6.7) takes such an axis's
    /// direction from the third column of its placement, where a FreeCAD origin axis runs along
    /// the first.
    pub pattern_axes: std::collections::HashMap<String, (solidcraft_kernel::api::record::Vec3, solidcraft_kernel::api::record::Vec3)>,
    /// A point on each model edge a feature's pick resolves to (cadmpeg states the edges a pick
    /// names in the current model, where it resolves them), in model coordinates: its carrier at
    /// the middle of its range. An edge whose point cannot be computed is absent.
    pub edge_points: std::collections::HashMap<String, solidcraft_kernel::api::record::Vec3>,
    /// How many B-rep faces the file's model holds. None: the file has no solid or surface to
    /// import, only sketches or other edges.
    pub faces: usize,
    /// The note that the file's drawings do not come in, when it holds any.
    pub drawings_note: Option<String>,
    /// The sketches FreeCAD does not show, by feature id. A file saved with a window says it with
    /// its views: a sketch switched off itself, or in a body, part or assembly that is. A file saved
    /// without one has only each object's own `Visibility`, which does not tell a sketch that was
    /// switched off from one that was never shown: there, only a hidden sketch that another object
    /// was built from is among them.
    pub hidden_sketches: std::collections::HashSet<String>,
    /// The shapes the file stores for the states of its design, read when asked for.
    pub stored: StoredShapes,
}

/// The shapes a FreeCAD file stores for the states of its design (FreeCAD keeps the shape after
/// each feature of a PartDesign body), read into B-rep records when asked for: a caller that asks
/// for none reads none. It holds the decoded file.
#[derive(Clone, Default)]
pub struct StoredShapes(pub(crate) Option<std::sync::Arc<freecad_history::Decoded>>);

impl std::fmt::Debug for StoredShapes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StoredShapes")
    }
}

impl StoredShapes {
    /// The shape the file stores for the state after feature `id`, as B-rep records in the
    /// feature's own coordinates, to be placed as [`DesignHistory::placements`] places the
    /// feature. `None` when the file stores no state there. A panic inside cadmpeg or the kernel
    /// is `None` too. An error, the reason, when a body of the state was not read: the bodies
    /// that were read are not the shape.
    pub fn after(&self, id: &str) -> Option<Result<solidcraft_kernel::ImportRecords, String>> {
        let file = self.0.as_deref()?;
        solidcraft_kernel::guard("cadmpeg stored shape", || Ok(file.state_after(id))).ok().flatten()
    }

    /// Whether the file hides the shape of the object that feature `id` is: an object the user
    /// hid in FreeCAD, which the file's solids come in without. `false` for a feature inside a
    /// PartDesign body, which FreeCAD shows only through its body, and for one with no shape.
    pub fn hidden(&self, id: &str) -> bool {
        let Some(file) = self.0.as_deref() else { return false };
        solidcraft_kernel::guard("cadmpeg stored shape", || Ok(file.hidden_after(id))).unwrap_or(false)
    }
}

/// A component placement of a [`MeshScene`].
#[derive(Clone, Debug)]
pub struct MeshPlace {
    pub slot: usize,
    pub parent: Option<usize>,
    pub transform: [[f64; 4]; 4],
}

/// An OpenUSD file read as mesh bodies and a component plan.
#[derive(Clone, Debug)]
pub struct MeshScene {
    pub meshes: Vec<solidcraft_doc::MeshData>,
    /// Each mesh body's look from its material or display colour (`None`: neither).
    pub looks: Vec<Option<solidcraft_doc::appearance::Look>>,
    /// The components, by name.
    pub slots: Vec<String>,
    pub places: Vec<MeshPlace>,
    /// The component each mesh body goes into (`None`: the import's own).
    pub bodies: Vec<Option<usize>>,
    pub warnings: Vec<String>,
    /// Whether the file says its Y axis is up (OpenUSD's default when it says nothing).
    pub y_up: bool,
    /// The file's name without its folders and extension, cleaned: the import's own name.
    pub stem: String,
}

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
    /// A Creo part or assembly (`.prt`, `.asm`, each also saved as `.prt.3`, `.asm.12`, ...).
    Creo,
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
const CREO: FormatInfo = FormatInfo { format: Format::Creo, name: "Creo", extensions: &["prt", "asm"] };
const FORMATS: &[FormatInfo] = &[FREECAD, RHINO, USD, IGES, CREO];

impl Format {
    /// The format's name and extensions.
    pub fn info(self) -> &'static FormatInfo {
        match self {
            Format::FreeCad => &FREECAD,
            Format::Rhino => &RHINO,
            Format::Usd => &USD,
            Format::Iges => &IGES,
            Format::Creo => &CREO,
        }
    }

    /// The id of the cadmpeg codec that reads the format.
    fn codec(self) -> &'static str {
        match self {
            Format::FreeCad => "fcstd",
            Format::Rhino => "rhino",
            Format::Usd => "usd",
            Format::Iges => "iges",
            Format::Creo => "creo",
        }
    }

    /// The format a cadmpeg codec id reads: `None` for a codec this crate does not offer.
    fn of_codec(id: &str) -> Option<Format> {
        [Format::FreeCad, Format::Rhino, Format::Usd, Format::Iges, Format::Creo].into_iter().find(|f| f.codec() == id)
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
    /// Read the file's bodies ([`Imported::records`]); `false` leaves them empty, for a caller that
    /// wants only [`ImportOptions::history`] or [`ImportOptions::meshes`] and wants them whether or
    /// not the bodies read.
    pub bodies: bool,
    /// FreeCAD: also read the design history ([`Imported::history`]).
    pub history: bool,
    /// OpenUSD: also read the meshes and the prim tree as a mesh import ([`Imported::meshes`]).
    pub meshes: bool,
    /// Creo: where an assembly's parts and subassemblies are read from. `None` (the default, and
    /// a host with no files, such as the browser) leaves each out with a warning.
    pub siblings: Option<Siblings>,
}

/// The files a Creo assembly places, each saved apart from it: called with a component's model
/// name as the assembly stores it (`BRACKET`) and the extension its kind says (`prt` or `asm`;
/// empty when the assembly does not say), it gives the file's name and bytes, or `None` when
/// there is no such file. The name comes from the file being read, so it is untrusted: a caller
/// matches it against the files it has, never joins it onto a path.
#[derive(Clone)]
pub struct Siblings(pub std::sync::Arc<dyn Fn(&str, &str) -> Option<(String, Vec<u8>)> + Send + Sync>);

impl std::fmt::Debug for Siblings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Siblings")
    }
}

impl ImportOptions {
    /// Options for a file called `name`, with the [`DEFAULT_MAX_BYTES`] limit.
    pub fn new(name: impl Into<String>) -> Self {
        ImportOptions {
            name: name.into(),
            max_bytes: DEFAULT_MAX_BYTES,
            iges_system: utf8_iges_system,
            bodies: true,
            history: false,
            meshes: false,
            siblings: None,
        }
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
    /// The design history, when asked for ([`ImportOptions::history`]) of a FreeCAD file; the
    /// error says why it was not read, and does not fail the import.
    pub history: Option<Result<DesignHistory, String>>,
    /// The meshes, when asked for ([`ImportOptions::meshes`]) of an OpenUSD file; the error says
    /// why there are none, and does not fail the import.
    pub meshes: Option<Result<MeshScene, String>>,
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
    /// The decoder exceeded its retained-byte budget. The import size setting scales this
    /// budget, but cannot help with an allocation failure or a fixed structural limit.
    #[error("{detail}")]
    ImportMemory { detail: String, required: u64 },
    /// The contents are not the format asked for, or no format cadmpeg reads.
    #[error("{0}")]
    WrongFormat(String),
    /// cadmpeg could not decode the file, or the model it read is invalid.
    #[error("{0}")]
    Unreadable(String),
    /// The file read, but holds no geometry, or no solid that can be imported.
    #[error("{0}")]
    NothingToImport(String),
    /// The design cannot be written as the format asked for, with why.
    #[error("{0}")]
    Unwritable(String),
    /// The export needs the meshes of these bodies ([`Meshes::OnRequest`]): their places in
    /// [`Structure::parts`] when the model's structure was written, else in [`ExportModel::shown`].
    /// Every such body is listed. Give each its [`ExportBody::mesh`] and export again.
    #[error("the meshes of bodies {0:?} are needed")]
    MeshesWanted(Vec<usize>),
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
    let chain = creo::Chain::default();
    let (mut imported, sources) = read_nested(bytes, format, options, &chain)?;
    if format == Format::Creo {
        let name = std::path::Path::new(&options.name).file_name().map_or_else(|| options.name.clone(), |n| n.to_string_lossy().to_string());
        creo::say_first(&mut imported, &name, &sources, &chain);
    }
    Ok(imported)
}

/// [`read`], for a file that `chain` (the Creo assemblies above it, outermost first) places, with
/// the part each of its bodies is (Creo; empty for other formats).
pub(crate) fn read_nested(
    bytes: &[u8],
    format: Format,
    options: &ImportOptions,
    chain: &creo::Chain,
) -> Result<(Imported, Vec<creo::Source>), ExchangeError> {
    let path = std::path::Path::new(&options.name);
    let name = path.file_name().map_or_else(|| options.name.clone(), |s| s.to_string_lossy().to_string());
    if bytes.len() as u64 > options.max_bytes {
        return Err(ExchangeError::TooLarge(format!(
            "{name}: the file is {} bytes, more than the limit of {} bytes",
            bytes.len(),
            options.max_bytes
        )));
    }
    // A Creo assembly's parts are files of their own, read as it places them.
    let externals = (format == Format::Creo).then(|| creo::Externals::new(&name, options, chain));
    let (records, mut warnings, refused, y_up) = if options.bodies {
        read_bodies(bytes, format, options, &name, externals.as_ref()).map_err(|e| match (e, &externals) {
            (ExchangeError::NothingToImport(why), Some(externals)) => {
                let more = externals.unsaid(&[&why]);
                ExchangeError::NothingToImport(std::iter::once(why).chain(more).collect::<Vec<_>>().join("; "))
            }
            (e, _) => e,
        })?
    } else {
        (solidcraft_kernel::ImportRecords::new(Vec::new(), Vec::new(), Vec::new(), String::new()), Vec::new(), Vec::new(), false)
    };
    // The history and the meshes come from decodes of their own, so each reads whether or not
    // the bodies do.
    let history = (options.history && format == Format::FreeCad).then(|| freecad_history::read(&name, bytes, options.max_bytes));
    let meshes = (options.meshes && format == Format::Usd).then(|| usd_meshes::read_usd_meshes(bytes, &options.name, options.max_bytes));
    if let Some(externals) = &externals {
        let said: Vec<&String> = records.warnings.iter().chain(&warnings).collect();
        let more = externals.unsaid(&said);
        warnings.extend(more);
    }
    let sources = externals.map(|e| e.take_sources(records.bodies.len())).unwrap_or_default();
    Ok((Imported { format, records, warnings, refused, y_up, history, meshes }, sources))
}

type Bodies = (solidcraft_kernel::ImportRecords, Vec<String>, Vec<Refused>, bool);

/// The bodies of `bytes`, a file called `name` of `format`: its records, warnings, refused bodies
/// and whether it says Y is up. A Creo assembly's parts are read through `externals`.
fn read_bodies(
    bytes: &[u8],
    format: Format,
    options: &ImportOptions,
    name: &str,
    externals: Option<&creo::Externals>,
) -> Result<Bodies, ExchangeError> {
    let extensions = format.info().extensions;
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).filter(|e| extensions.contains(&e.as_str()));
    let ext = ext.or_else(|| extensions.first().map(|e| e.to_string())).unwrap_or_default();
    // cadmpeg checks each OpenUSD layer's encoding from its first bytes; the extension only
    // decides when they say nothing, and a `.usd` layer is binary unless it says otherwise.
    let ext = if ext == "usd" { String::from("usdc") } else { ext };
    let (_, decoded) = decode::decode(name, &ext, bytes, &[format.codec()], options.max_bytes)?;
    let (mut ir, report, _) = decoded.into_parts();
    if format == Format::Usd {
        usd_names::show_display_names(&mut ir);
    }
    let y_up = format == Format::Usd && decode::says_y_up(&ir);
    // A Rhino object's colour is often its layer's default (black), which is not how Rhino
    // shades it; the other formats' colours are how the part looks, black too. Where OpenUSD gives
    // a B-rep a mesh to show it with, a B-rep that cannot be read comes in as that mesh.
    let (colours, shown) = (format != Format::Rhino, format == Format::Usd);
    // The program that wrote the file, named as SolidCraft's own readers name it.
    let (records, warnings, refused) = records::records_of(
        name,
        format.codec(),
        ir,
        &report,
        bytes,
        options.max_bytes,
        &|ir| match format {
            Format::Iges => (options.iges_system)(&decode::iges_global(ir)),
            Format::FreeCad => "FreeCAD".into(),
            Format::Rhino => "Rhino".into(),
            Format::Usd => "OpenUSD".into(),
            Format::Creo => "Creo".into(),
        },
        colours,
        shown,
        externals,
    )?;
    if let Some(externals) = externals
        && let Some(faces) = creo::faces_in_file(report)
    {
        externals.set_faces(faces);
    }
    Ok((records, warnings, refused, y_up))
}

/// Why a FreeCAD file is not written.
pub const FREECAD_REFUSED: &str = "FreeCAD files cannot be exported yet: cadmpeg's FreeCAD writer only writes back a FreeCAD file it read, \
     and makes no new one from a design";

/// Why a Rhino file is not written in the browser.
pub const RHINO_IN_BROWSER: &str = "Rhino files cannot be exported in the browser yet: cadmpeg's Rhino writer needs a temporary file";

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

/// How [`export`] writes a design.
#[derive(Clone, Debug, Default)]
pub struct ExportOptions {
    /// The file's name: its stem names the root when the design's own name is blank, and its
    /// extension picks OpenUSD's encoding (`.usda` text, `.usdc` or `.usd` binary, `.usdz` package).
    pub name: String,
    /// OpenUSD: the joints, grounding and each component's mass written as physics, when the model
    /// has them ([`ExportModel::physics`]).
    pub physics: bool,
    /// OpenUSD: each body as its mesh alone, without its exact shape (B-rep).
    pub meshes_only: bool,
    /// OpenUSD: how the physics is written, when [`Self::physics`] asks for it.
    pub simulation: Simulation,
    /// OpenUSD: the root prim's name. Default: the design's name, else the file's stem.
    pub root_name: Option<String>,
    /// OpenUSD: name each placement after its component when the component is placed once, rather
    /// than after the placement (`Arm` rather than `Arm_1`).
    pub component_names: bool,
    /// OpenUSD: the stage says Y is up, and one prim under its root turns the design, which has Z
    /// up, to stand in it. Not with physics written: its world frames and gravity are Z-up.
    pub y_up: bool,
    /// OpenUSD: the colour (sRGB) of a material for each body with no look and no colour; `None`
    /// writes such a body with no material.
    pub default_colour: Option<[u8; 3]>,
}

/// How a motion link between two joints is written in an OpenUSD physics export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CouplingForm {
    /// A mimic constraint on the follower joint (`PhysxMimicJointAPI`), which keeps the coupling
    /// inside the articulation: Newton and PhysX both read it.
    Mimic,
    /// A PhysX gear or rack-and-pinion joint beside the articulation, as physics exports always
    /// wrote them.
    #[default]
    Joint,
}

/// How a design's physics is written for a simulator.
#[derive(Clone, Debug, PartialEq)]
pub struct Simulation {
    /// The grounded placements are not fixed to the world: the robot floats, its articulation
    /// rooted where the grounding put it.
    pub floating_base: bool,
    /// A `PhysicsScene` is written (gravity), which an asset loaded into a simulator's own scene
    /// leaves out.
    pub scene: bool,
    /// How motion links are written.
    pub couplings: CouplingForm,
    /// How far past its leader's range a follower's limits reach (degrees for a revolute
    /// follower, mm for a slider), so that the leader's own limit always stops the pair first.
    pub follower_margin: f64,
    /// Whether an articulation's links collide with each other: `None` leaves it to the simulator.
    pub self_collision: Option<bool>,
}

impl Default for Simulation {
    fn default() -> Self {
        Simulation { floating_base: false, scene: true, couplings: CouplingForm::Joint, follower_margin: 0.0, self_collision: None }
    }
}

/// Which bodies of a model [`export`] reads the mesh of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Meshes {
    /// Every body: the writer writes a mesh beside each exact shape, or the export is asked for
    /// meshes only.
    Every,
    /// Each mesh body, and the bodies [`export`] asks for with [`ExchangeError::MeshesWanted`]: the
    /// bodies whose exact shape the writer cannot write.
    OnRequest,
}

/// What an export of a format reads of the model: whether it holds the design's components and
/// placements ([`Structure::parts`]; else the bodies are [`ExportModel::shown`]), and which
/// bodies need their meshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportNeeds {
    pub products: bool,
    pub meshes: Meshes,
}

/// What [`export`] reads of a model for `format` with `options`.
pub fn needs(format: Format, options: &ExportOptions) -> ExportNeeds {
    export_write::needs(export_write::Target::of(format), options)
}

/// A body's mass (kg), its centre of mass (mm) and inertia about it (kg mm²) in its component's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyMass {
    pub mass: f64,
    pub centre: cad_values::Vec3,
    pub inertia: [[f64; 3]; 3],
}

/// A body of a design as an export takes it: its geometry and what it looks like.
pub struct ExportBody {
    /// The body's name in the design, and its definition's.
    pub name: String,
    pub definition: String,
    /// A mesh body (no B-rep).
    pub is_mesh: bool,
    /// Its B-rep record (the error says why it has none): in the world for
    /// [`ExportModel::shown`], in its component's frame for [`Structure::parts`].
    pub record: Result<std::sync::Arc<solidcraft_kernel::api::record::brep::Brep>, String>,
    /// The mesh the design is drawn with at the export's quality, for the same geometry (the
    /// error says why it was not made): `None` when io was not asked to make it ([`needs`]).
    pub mesh: Option<Result<solidcraft_geom::Mesh, String>>,
    /// The matrix that takes the body into its component's frame, when it is not already there.
    pub offset: Option<solidcraft_doc::Mat>,
    /// The matrix that takes the body's definition frame to its mesh's.
    pub source_transform: solidcraft_doc::Mat,
    /// Its look, its colour (sRGB, 0 to 1) and opacity, and the look of each face of its own.
    pub look: Option<solidcraft_doc::appearance::Look>,
    pub colour: Option<[f32; 3]>,
    pub opacity: f64,
    pub face_looks: Vec<(usize, solidcraft_doc::appearance::Look)>,
}

/// A body as the design shows it, for a format that holds no components.
pub struct ShownBody {
    pub body: ExportBody,
    /// What the view hides.
    pub hidden: bool,
}

/// A body of a component, in the component's frame.
pub struct Part {
    pub body: ExportBody,
    /// Why it could not be taken into its component's frame, when it could not: it is not written.
    pub frame_error: Option<String>,
    /// The component that holds it (0: the design itself).
    pub component: u64,
    /// In how many of its component's shown placements the view hides it.
    pub hidden_in: usize,
    /// What it weighs, when physics is asked for: its mass, `None` when it is not a closed solid,
    /// or why it could not be measured.
    pub mass: Option<Result<Option<BodyMass>, String>>,
    /// What it is to a simulator (`body.collision`).
    pub collision: solidcraft_doc::CollisionShape,
    /// Its material's name and contact properties, when the material has them.
    pub contact: Option<(String, solidcraft_doc::ContactProperties)>,
    /// Whether it is a closed solid: an open surface has no inside to collide with.
    pub closed: bool,
}

/// A placement of a component in another (or in the design).
#[derive(Clone, Debug)]
pub struct ExportPlacement {
    pub id: u64,
    /// The component placed, and the one it is placed in (0: the design itself).
    pub component: u64,
    pub parent: u64,
    pub name: String,
    /// Column-major, mm.
    pub transform: solidcraft_doc::Mat,
    pub grounded: bool,
}

/// A design's components and placements.
pub struct Structure {
    /// Each component's id and name.
    pub components: Vec<Component>,
    pub placements: Vec<ExportPlacement>,
    /// Each model body in its component's frame; empty when the writer does not hold the structure
    /// or the placements cannot be written ([`Structure::unplaced`]), when [`ExportModel::shown`] is read.
    pub parts: Vec<Part>,
    /// The occurrence paths the design's own walk reaches, and whether that walk reached them all.
    pub walked: std::collections::HashSet<Vec<u64>>,
    pub complete: bool,
    /// The paths of each component's placements the view shows.
    pub shown: std::collections::HashMap<u64, Vec<Vec<u64>>>,
    /// The paths of the placements the view hides itself.
    pub hidden_placements: std::collections::HashSet<Vec<u64>>,
    /// Why the placements cannot be written, naming the first that stops it (a mirror, a number
    /// that is not finite, or a part two copies of a flexible subassembly show in different
    /// places): the bodies are then written where the design shows them.
    pub unplaced: Option<String>,
}

/// A component of a design.
#[derive(Clone, Debug)]
pub struct Component {
    pub id: u64,
    pub name: String,
}

/// One end of a joint: a placement, or the design itself (occurrence 0, the world).
#[derive(Clone, Debug, Default)]
pub struct Side {
    pub occurrence: u64,
    /// The placement's path, as the design's joint solver moves it.
    pub path: Vec<u64>,
}

/// A joint of the design, with what resolving it needs.
#[derive(Clone, Debug)]
pub struct ExportJoint {
    pub joint: solidcraft_doc::joints::Joint,
    /// The two connector frames in their placements' components' frames (column-major, mm), when
    /// both origins resolve.
    pub frames: Option<[solidcraft_doc::Mat; 2]>,
    pub a: Side,
    pub b: Side,
    /// The side the joint's motion moves.
    pub moving: Side,
}

/// The design's joints and motion links.
#[derive(Clone, Debug)]
pub struct ExportPhysics {
    pub joints: Vec<ExportJoint>,
    pub links: Vec<solidcraft_doc::joints::MotionLink>,
    /// A placement (its path) whose link frame is moved to a point of its component's frame (mm):
    /// its meshes, mass and joint frames are written about that point, its axes kept, so nothing
    /// moves in the world.
    pub base_frame: Option<(Vec<u64>, [f64; 3])>,
}

/// A design as [`export`] takes it.
pub struct ExportModel {
    /// The design's name.
    pub name: String,
    /// The whole design is chosen, not some of its bodies.
    pub whole: bool,
    /// The chosen bodies where the design shows them (the error says why none is chosen).
    pub shown: Result<Vec<ShownBody>, String>,
    /// The design's components and placements, when the whole design has placements.
    pub structure: Option<Structure>,
    /// Its physics, when the whole design has components with rigid placements.
    pub physics: Option<ExportPhysics>,
    /// The textures, pictures and optics of its render setups.
    pub surfaces: Vec<SurfacePlan>,
    pub decals: Vec<DecalPlan>,
    pub optics: Vec<OpticsPlan>,
}

/// A file written by [`export`].
#[derive(Clone, Debug)]
pub struct Exported {
    pub bytes: Vec<u8>,
    /// What the file could not carry.
    pub warnings: Vec<String>,
    /// OpenUSD physics: the design's joints written, with what the file holds of each.
    pub joints: Vec<WrittenJoint>,
}

/// `model` as a file of `format`, called `options.name`. OpenUSD, Rhino and IGES are written;
/// FreeCAD ([`FREECAD_REFUSED`]) and Creo are refused.
pub fn export(model: &ExportModel, format: Format, options: &ExportOptions) -> Result<Exported, ExchangeError> {
    solidcraft_kernel::guard("cadmpeg export", || Ok(export_write::write(model, export_write::Target::of(format), options)))
        .unwrap_or_else(|e| Err(ExchangeError::Internal(e.to_string())))
}

/// A number a joint value saves for a run or a simulator (`joint.dynamics`, `joint.limits`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JointSetting {
    /// N·m·s/rad or N·s/m.
    Damping,
    /// N·m or N.
    Friction,
    /// kg·m² or kg.
    Armature,
    /// N·m or N.
    EffortLimit,
    /// rad/s or m/s.
    SpeedLimit,
    /// N·m/rad or N/m.
    DriveStiffness,
    /// N·m·s/rad or N·s/m.
    DriveDamping,
    /// rad or m.
    DriveTarget,
    /// rad or mm.
    LowerLimit,
    /// rad or mm.
    UpperLimit,
}

/// One value a file holds of a joint.
#[derive(Clone, Debug, PartialEq)]
pub struct FileValue {
    /// Which of the joint's values it is of, as the design counts them: a cylindrical joint's angle
    /// is 0 and its slide 1.
    pub index: usize,
    pub setting: JointSetting,
    /// The attribute of the joint's prim that holds it.
    pub attribute: String,
    /// In the design's unit ([`JointSetting`]), whatever unit the file has it in.
    pub value: f64,
}

/// One side of a joint in a file.
#[derive(Clone, Debug, PartialEq)]
pub struct FileSide {
    /// The placed part's name; `None` for the world.
    pub part: Option<String>,
    /// The joint's frame on it, in the world, its z the joint's axis (mm).
    pub frame: solidcraft_doc::Mat,
}

/// A joint as a file holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct FileJoint {
    /// Its name: the design's in the model an export writes, the prim's in a file read.
    pub name: String,
    /// `None` for a motion the design's joints do not have.
    pub kind: Option<solidcraft_doc::joints::JointKind>,
    /// Side A (`physics:body0`) and side B (`physics:body1`). A positive value moves B against A.
    pub sides: [Option<FileSide>; 2],
    pub values: Vec<FileValue>,
}

/// A joint an export wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct WrittenJoint {
    /// The design's joint.
    pub joint: u64,
    /// The joint whose range its limits come from through a motion link, when it saves none.
    pub limits_from: Option<u64>,
    /// A motion link the file holds, as a mimic or a coupling joint, drives it.
    pub linked: bool,
    pub file: FileJoint,
}

/// What an OpenUSD physics export holds of `j`'s saved settings, without writing one: worked out
/// by the functions the export builds the joint with.
pub fn usd_joint_values(j: &solidcraft_doc::joints::Joint) -> Vec<FileValue> {
    usd_joints::usd_joint_values(j)
}

/// The joints an OpenUSD file (`file` is its name) holds, in the file's order. Panics inside
/// cadmpeg become errors.
pub fn read_usd_joints(bytes: &[u8], file: &str, max_bytes: u64) -> Result<Vec<FileJoint>, ExchangeError> {
    usd_joints::read_usd_joints(bytes, file, max_bytes)
}

/// The joint of `read` each of `written` became, `None` for one the file does not hold. Each prim is
/// of one joint, of its kind: the one it is named for exactly before one it could be numbered for
/// (`Arm_2` is joint `Arm_2`, else a second `Arm`), and one between the same parts first.
pub fn match_joints(written: &[WrittenJoint], read: Vec<FileJoint>) -> Vec<Option<FileJoint>> {
    usd_joints::match_joints(written, read)
}
