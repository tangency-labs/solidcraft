//! SolidCraft's one boundary to cadmpeg, the codec library that reads the CAD formats SolidCraft
//! does not own (RFC 0021, `docs/rfcs/0021-cadmpeg-boundary.md`): FreeCAD, Rhino, OpenUSD and IGES.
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
mod decode;
mod design_history;
mod export_build;
mod export_physics;
#[cfg(test)]
mod export_tests;
mod export_textures;
mod export_write;
mod freecad_history;
mod records;
#[cfg(test)]
mod tests;
mod usd_meshes;
mod validation;

#[doc(hidden)]
pub mod staged;

/// The size limit [`ImportOptions::new`] sets, and the size cadmpeg's decoding caps are scaled
/// against: the default limit for STEP and the other CAD files read as an Import feature.
pub const DEFAULT_MAX_BYTES: u64 = 512 << 20;

/// A row-major 4 × 4 placement matrix of a FreeCAD file's objects.
type Mat4 = [[f64; 4]; 4];

/// A FreeCAD file's design history: what `crates/io` rebuilds as SolidCraft features.
#[derive(Clone, Debug)]
pub struct DesignHistory {
    /// The features in history order ([`design_history`]).
    pub features: Vec<HistoryFeature>,
    /// The sketches, by sketch id.
    pub sketches: std::collections::HashMap<String, HistorySketch>,
    /// Each FreeCAD object's placement (by object name), a row-major 4 × 4 matrix. A body's
    /// features are placed in it; a feature's stored shape is placed by its own.
    pub placements: std::collections::HashMap<String, [[f64; 4]; 4]>,
    /// The origin axis (origin, direction) a LinearPattern's `Direction` or a PolarPattern's
    /// `Axis` names, by pattern object name, from the axis object's placement (an origin axis
    /// runs along its placement's first column).
    pub pattern_axes: std::collections::HashMap<String, (solidcraft_kernel::api::record::Vec3, solidcraft_kernel::api::record::Vec3)>,
    /// How many B-rep faces the file's current model holds. None: the file has no solid or
    /// surface to import, only sketches or other edges.
    pub faces: usize,
}

// The history's own types (`design_history` reads them from cadmpeg's design layer).

/// How a feature's material meets the body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combine {
    New,
    Join,
    Cut,
    Intersect,
}

/// Where one side of an extrusion ends.
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryLimit {
    /// A length from the sketch plane (mm).
    Length(f64),
    ThroughAll,
    /// Anything else (to a face, up to the next or last face), named.
    Other(&'static str),
}

/// How far an extrusion goes.
#[derive(Clone, Debug, PartialEq)]
pub enum HistorySpan {
    OneSided(HistoryLimit),
    /// `first` along the direction, `second` against it.
    TwoSided {
        first: HistoryLimit,
        second: HistoryLimit,
    },
    /// A total length split evenly about the sketch plane, or through all both ways.
    Symmetric(HistoryLimit),
    Unknown,
}

/// A Pad or Pocket. The direction is the way the material goes (a Pocket's already turned).
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryExtrude {
    /// The profile's sketch id, when the profile is a whole sketch.
    pub sketch: Option<String>,
    /// Starts off the sketch plane.
    pub off_plane: bool,
    /// Makes a sheet or a thin wall, not a solid.
    pub not_solid: bool,
    /// Along the sketch normal (reversed or not) when `None`; else this direction.
    pub along: Option<cad_values::Vec3>,
    pub reversed: bool,
    pub span: HistorySpan,
    pub drafted: bool,
    pub combine: Combine,
}

/// How far a revolution turns (radians), or `None` for a side that is not an angle.
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryTurn {
    OneSided(Option<f64>),
    Symmetric(Option<f64>),
    TwoSided(Option<f64>, Option<f64>),
    Unknown,
}

/// A Revolution or Groove.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryRevolve {
    pub sketch: Option<String>,
    /// (a point on it, its direction), in the body's frame.
    pub axis: Option<(cad_values::Vec3, cad_values::Vec3)>,
    pub turn: HistoryTurn,
    pub combine: Combine,
}

/// A Part or PartDesign primitive, with its sizes (mm) and angles (radians).
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryShape {
    Box { length: f64, width: f64, height: f64 },
    Cylinder { radius: f64, height: f64, angle: Option<f64> },
    Cone { radius1: f64, radius2: f64, height: f64, angle: Option<f64> },
    Sphere { radius: f64, latitudes: [Option<f64>; 2], longitude: Option<f64> },
    Torus { major: f64, minor: f64, latitudes: [Option<f64>; 2], longitude: Option<f64> },
    Other(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryPrimitive {
    pub shape: HistoryShape,
    pub combine: Combine,
}

/// One edge a fillet or chamfer rounds: FreeCAD's sub-element name in the shape of the feature
/// it acts on, and a point on it when cadmpeg states which model edge it is.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEdge {
    /// The feature whose shape holds the edge (its object name).
    pub within: Option<String>,
    /// FreeCAD's name for it ("Edge3").
    pub name: Option<String>,
    /// A point on the edge, in the coordinates of the shape it is in.
    pub point: Option<cad_values::Vec3>,
}

/// One set of edges of a fillet or chamfer with its size.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEdgeSet {
    pub edges: Vec<HistoryEdge>,
    /// The edges could not all be read (cadmpeg states them unread).
    pub unread: bool,
    /// Fillet: the constant radius (mm); chamfer: the distance (mm).
    pub size: Option<f64>,
    /// Chamfer: a second distance (mm).
    pub size2: Option<f64>,
    /// Chamfer: the angle (radians).
    pub angle: Option<f64>,
    pub flip: bool,
    /// Not a constant radius fillet or a chamfer this reads.
    pub other: Option<&'static str>,
}

/// How a pattern lays out its copies.
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryLayout {
    Mirror {
        origin: cad_values::Vec3,
        normal: cad_values::Vec3,
    },
    /// `spacing` between neighbours (mm).
    Linear {
        direction: Option<cad_values::Vec3>,
        count: Option<u64>,
        spacing: Option<f64>,
    },
    /// `angle` from the first copy to the last (radians), FreeCAD's Angle.
    Circular {
        axis: Option<(cad_values::Vec3, cad_values::Vec3)>,
        count: Option<u64>,
        angle: Option<f64>,
    },
    Other(&'static str),
}

/// A Mirrored, LinearPattern or PolarPattern.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryPattern {
    /// The ids of the features it copies; `None` when it copies something else.
    pub seeds: Option<Vec<String>>,
    pub layout: HistoryLayout,
}

/// What a FreeCAD feature does, as far as SolidCraft rebuilds it.
#[derive(Clone, Debug, PartialEq)]
pub enum HistoryOperation {
    /// A sketch, by its sketch id.
    Sketch(String),
    /// A datum plane, line, point or frame: no solid.
    Datum,
    /// A shape stored with no history (a binder's copy, a Part feature's shape): no feature.
    Stored,
    Extrude(HistoryExtrude),
    Revolve(HistoryRevolve),
    Primitive(HistoryPrimitive),
    Fillet(Vec<HistoryEdgeSet>),
    Chamfer(Vec<HistoryEdgeSet>),
    Pattern(HistoryPattern),
    /// Anything else, named for the error that says it is not rebuilt.
    Other(&'static str),
}

/// One FreeCAD feature, in history order.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryFeature {
    /// cadmpeg's feature id.
    pub id: String,
    /// The FreeCAD Label: what the user sees, and the name the rebuilt feature takes.
    pub name: String,
    /// FreeCAD's internal object name.
    pub object: String,
    /// The Label of the PartDesign Body the feature is in, if any.
    pub body: Option<String>,
    /// That Body's internal object name.
    pub body_object: Option<String>,
    pub suppressed: bool,
    pub operation: HistoryOperation,
}

/// The parts of a sketch curve a point can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PointRole {
    Start,
    End,
    Center,
}

/// One sketch entity's geometry, in the sketch's (u, v).
#[derive(Clone, Debug, PartialEq)]
pub enum SketchGeometry {
    /// A point; `of` is the curve and role it is a defining point of (a line's end, a centre).
    Point {
        at: cad_values::Vec2,
        of: Option<(String, PointRole)>,
    },
    Line {
        start: cad_values::Vec2,
        end: cad_values::Vec2,
    },
    Circle {
        center: cad_values::Vec2,
        radius: f64,
    },
    /// Counterclockwise from `start` to `end` (radians).
    Arc {
        center: cad_values::Vec2,
        radius: f64,
        start: f64,
        end: f64,
    },
    /// Geometry from outside the sketch (external) or the sketch's own axes: no profile.
    Reference,
    Other(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SketchItem {
    pub id: String,
    pub construction: bool,
    pub geometry: SketchGeometry,
}

/// What a constraint names.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SketchOperand {
    Entity(String),
    Origin,
    HorizontalAxis,
    VerticalAxis,
    /// Model geometry or anything else.
    Other,
}

/// A sketch constraint, as far as SolidCraft carries constraints over.
#[derive(Clone, Debug, PartialEq)]
pub enum SketchRule {
    Coincident(SketchOperand, SketchOperand),
    Horizontal(SketchOperand, Option<SketchOperand>),
    Vertical(SketchOperand, Option<SketchOperand>),
    Parallel(SketchOperand, SketchOperand),
    Perpendicular(SketchOperand, SketchOperand),
    Tangent(SketchOperand, SketchOperand),
    Equal(Vec<SketchOperand>),
    Collinear(SketchOperand, SketchOperand),
    Concentric(SketchOperand, SketchOperand),
    Midpoint {
        point: String,
        of: SketchOperand,
    },
    Symmetric {
        a: SketchOperand,
        b: SketchOperand,
        about: SketchOperand,
    },
    Fixed(SketchOperand),
    /// `along`: `None` aligned (true distance), `Some(true)` horizontal, `Some(false)` vertical.
    Distance {
        a: SketchOperand,
        b: SketchOperand,
        along: Option<bool>,
        value: Option<f64>,
    },
    /// The angle between two lines (radians).
    Angle {
        a: SketchOperand,
        b: SketchOperand,
        value: Option<f64>,
    },
    Radius {
        of: String,
        value: Option<f64>,
    },
    Diameter {
        of: String,
        value: Option<f64>,
    },
    Length {
        of: Vec<String>,
        value: Option<f64>,
    },
    Other(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SketchConstraintItem {
    pub rule: SketchRule,
    /// A reference (driven) dimension, not a driving one.
    pub driven: bool,
}

/// A planar sketch.
#[derive(Clone, Debug, PartialEq)]
pub struct HistorySketch {
    /// Its plane: (origin, u axis, normal) in its body's frame.
    pub frame: Option<(cad_values::Vec3, cad_values::Vec3, cad_values::Vec3)>,
    pub entities: Vec<SketchItem>,
    /// The active constraints.
    pub constraints: Vec<SketchConstraintItem>,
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
    /// Read the file's bodies ([`Imported::records`]); `false` leaves them empty, for a caller that
    /// wants only [`ImportOptions::history`] or [`ImportOptions::meshes`] and wants them whether or
    /// not the bodies read.
    pub bodies: bool,
    /// FreeCAD: also read the design history ([`Imported::history`]).
    pub history: bool,
    /// OpenUSD: also read the meshes and the prim tree as a mesh import ([`Imported::meshes`]).
    pub meshes: bool,
}

impl ImportOptions {
    /// Options for a file called `name`, with the [`DEFAULT_MAX_BYTES`] limit.
    pub fn new(name: impl Into<String>) -> Self {
        ImportOptions { name: name.into(), max_bytes: DEFAULT_MAX_BYTES, iges_system: utf8_iges_system, bodies: true, history: false, meshes: false }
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
    let path = std::path::Path::new(&options.name);
    let name = path.file_name().map_or_else(|| options.name.clone(), |s| s.to_string_lossy().to_string());
    if bytes.len() as u64 > options.max_bytes {
        return Err(ExchangeError::TooLarge(format!(
            "{name}: the file is {} bytes, more than the limit of {} bytes",
            bytes.len(),
            options.max_bytes
        )));
    }
    let (records, warnings, refused, y_up) = if options.bodies {
        read_bodies(bytes, format, options, &name)?
    } else {
        (solidcraft_kernel::ImportRecords::new(Vec::new(), Vec::new(), Vec::new(), String::new()), Vec::new(), Vec::new(), false)
    };
    // The history and the meshes come from decodes of their own, so each reads whether or not
    // the bodies do.
    let history = (options.history && format == Format::FreeCad).then(|| freecad_history::read(&name, bytes, options.max_bytes));
    let meshes = (options.meshes && format == Format::Usd).then(|| usd_meshes::read_usd_meshes(bytes, &options.name, options.max_bytes));
    Ok(Imported { format, records, warnings, refused, y_up, history, meshes })
}

type Bodies = (solidcraft_kernel::ImportRecords, Vec<String>, Vec<Refused>, bool);

/// The bodies of `bytes`, a file called `name` of `format`: its records, warnings, refused bodies
/// and whether it says Y is up.
fn read_bodies(bytes: &[u8], format: Format, options: &ImportOptions, name: &str) -> Result<Bodies, ExchangeError> {
    let extensions = format.info().extensions;
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).filter(|e| extensions.contains(&e.as_str()));
    let ext = ext.or_else(|| extensions.first().map(|e| e.to_string())).unwrap_or_default();
    // cadmpeg checks each OpenUSD layer's encoding from its first bytes; the extension only
    // decides when they say nothing, and a `.usd` layer is binary unless it says otherwise.
    let ext = if ext == "usd" { String::from("usdc") } else { ext };
    let (_, decoded) = decode::decode(name, &ext, bytes, &[format.codec()], options.max_bytes)?;
    // CADIR 11 holds colours as sRGB, as SolidCraft does: cadmpeg's USD reader converts USD's
    // linear ones.
    let (ir, report, _) = decoded.into_parts();
    let y_up = format == Format::Usd && decode::says_y_up(&ir);
    // A Rhino object's colour is often its layer's default (black), which is not how Rhino
    // shades it; IGES's and OpenUSD's colours are how the part looks. Where OpenUSD gives a
    // B-rep a mesh to show it with, a B-rep that cannot be read comes in as that mesh.
    let (colours, shown) = (matches!(format, Format::Iges | Format::Usd), format == Format::Usd);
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
        },
        colours,
        shown,
    )?;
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
    /// or the placements are not all rigid ([`Structure::unplaced`]), when [`ExportModel::shown`] is read.
    pub parts: Vec<Part>,
    /// The occurrence paths the design's own walk reaches, and whether that walk reached them all.
    pub walked: std::collections::HashSet<Vec<u64>>,
    pub complete: bool,
    /// The paths of each component's placements the view shows.
    pub shown: std::collections::HashMap<u64, Vec<Vec<u64>>>,
    /// The paths of the placements the view hides itself.
    pub hidden_placements: std::collections::HashSet<Vec<u64>>,
    /// The name of the first placement that is not a rigid one (a mirror, or a number that is not
    /// finite): the bodies are then written where the design shows them.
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
}

/// `model` as a file of `format`, called `options.name`. OpenUSD, Rhino and IGES are written;
/// FreeCAD is refused ([`FREECAD_REFUSED`]).
pub fn export(model: &ExportModel, format: Format, options: &ExportOptions) -> Result<Exported, ExchangeError> {
    solidcraft_kernel::guard("cadmpeg export", || Ok(export_write::write(model, export_write::Target::of(format), options)))
        .unwrap_or_else(|e| Err(ExchangeError::Internal(e.to_string())))
}
