//! What a STEP or IGES export is given and gives back, as plain data: the bodies and products
//! to write ([`ExportBody`], [`ExportProduct`]), the file's header ([`StepHeader`]), the text and
//! the written identity of each body's faces, edges and vertices ([`StepExport`]), and the AP242
//! PMI written on them, as records and as drawings ([`StepPmi`] and its parts), with the like round features a
//! pattern size counts ([`RoundFeature`]), and the curves written beside the bodies or without any
//! ([`CurveSet`]: a sketch's). The kernel writes the entities; which
//! annotation becomes which record is decided above it.

use cad_values::{Plane, Vec2};
pub use solidcore_record::curve_set::{CurveSet, SetCurve};
pub use solidcore_record::step::protocol::Ap242Edition;
use std::collections::BTreeSet;

/// A whole round hole or boss of a body, as a PMI size of several like features (`4X Ø6`) counts
/// them: its faces (the body's face indices, ascending), its axis and its size.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundFeature {
    /// Its faces (record face indices), ascending.
    pub faces: Vec<usize>,
    /// Its rims (record edge indices), ascending: the circles at its two ends, as many pieces as
    /// they are split into. Seams and edges between two of its faces are not rims.
    pub rims: Vec<usize>,
    /// The axis point at its lower level along `axis`.
    pub origin: [f64; 3],
    /// The unit axis.
    pub axis: [f64; 3],
    /// The radius, mm.
    pub radius: f64,
    /// Its length along the axis, mm.
    pub length: f64,
    /// A hole rather than a boss.
    pub inward: bool,
}

/// A named, optionally coloured body to export (coordinates in its part's frame, mm), over the
/// build's body `B`.
pub struct ExportBody<'a, B> {
    /// The body's name.
    pub name: String,
    /// The body.
    pub body: &'a B,
    /// Its colour, when it has one.
    pub color: Option<[f32; 3]>,
}

/// A part or assembly: its own bodies and placed child products.
pub struct ExportProduct<'a, B> {
    /// `PRODUCT.id`; empty means no part number.
    pub part_number: String,
    /// `PRODUCT_DEFINITION_FORMATION.id`.
    pub revision: String,
    /// The product's name.
    pub name: String,
    /// Its own bodies.
    pub bodies: Vec<ExportBody<'a, B>>,
    /// (child product index, rigid placement in this product, column-major 4×4, occurrence name).
    pub children: Vec<(usize, [[f64; 4]; 4], String)>,
}

/// Header fields.
#[derive(Clone, Debug, Default)]
pub struct StepHeader {
    /// Part number for a single-part export; empty means unspecified.
    pub part_number: String,
    /// Revision for a single-part export; empty means unspecified.
    pub revision: String,
    /// FILE_NAME name (the file's own name).
    pub file_name: String,
    /// FILE_NAME time stamp (ISO 8601), empty when unknown.
    pub time_stamp: String,
    /// FILE_NAME author.
    pub author: String,
    /// FILE_NAME organization.
    pub organization: String,
    /// FILE_DESCRIPTION text; `SolidCraft model` when empty.
    pub description: String,
    /// The AP242 edition a STEP file declares (IGES has none).
    pub edition: Ap242Edition,
}

/// STEP text and the exact written identity of each input body's faces.
#[derive(Clone, Debug)]
pub struct StepExport {
    /// The complete STEP payload.
    pub text: String,
    /// `ADVANCED_FACE` ids indexed by input body, then source record face.
    /// A face used by no shell has id 0.
    pub face_ids: Vec<Vec<u64>>,
    /// `EDGE_CURVE` ids indexed by input body, then source record edge, 0 for an edge no written
    /// face uses and for a whole sphere's seam no PMI is on (its face is bounded by a pole instead).
    pub edge_ids: Vec<Vec<u64>>,
    /// `VERTEX_POINT` ids indexed by input body, then source record vertex, 0 for a vertex no
    /// written edge ends at.
    pub vertex_ids: Vec<Vec<u64>>,
}

/// A face the export wrote: input body index and the body's record face index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PmiFace {
    pub body: usize,
    pub face: usize,
}

/// An edge the export wrote: input body index and the body's record edge index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PmiEdge {
    pub body: usize,
    pub edge: usize,
}

/// A vertex the export wrote: input body index and the body's record vertex index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PmiVertex {
    pub body: usize,
    pub vertex: usize,
}

/// A face, an edge or a vertex of a datum feature, a toleranced feature or a dimensioned feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PmiItem {
    Face(PmiFace),
    Edge(PmiEdge),
    Vertex(PmiVertex),
    /// The centre of symmetry of a cylinder face (a hole or boss seen end on): its axis, written
    /// as supplemental geometry derived from the face. Only a dimension's end is a centre, and
    /// only on its own.
    Centre(PmiFace),
}

/// A material modifier, on a tolerance zone or a datum reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiMaterial {
    Maximum,
    Least,
}

/// A datum feature and the datum it establishes.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiDatum {
    /// The datum's letters (`A`, `AB`).
    pub label: String,
    /// The faces or edges of its datum feature, at least one.
    pub items: Vec<PmiItem>,
}

/// One compartment of a datum system, primary first.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiDatumRef {
    /// The letters of a [`PmiDatum`] written with the same export.
    pub label: String,
    pub material: Option<PmiMaterial>,
}

/// The geometric tolerance entity a tolerance is written as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiToleranceKind {
    Straightness,
    Flatness,
    Roundness,
    Cylindricity,
    LineProfile,
    SurfaceProfile,
    Parallelism,
    Perpendicularity,
    Angularity,
    Position,
    Coaxiality,
    Concentricity,
    Symmetry,
    CircularRunout,
    TotalRunout,
}

/// The shape of a tolerance zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiZone {
    /// Between two parallel lines or planes: no zone form is written.
    Width,
    /// Ø: a cylindrical or circular zone.
    Diameter,
    /// SØ: a spherical zone.
    SphericalDiameter,
}

/// A geometric tolerance on faces or edges.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiTolerance {
    pub kind: PmiToleranceKind,
    /// The tolerance's name in the file (the frame's id, say); may be empty.
    pub name: String,
    /// The zone's size, mm.
    pub value_mm: f64,
    pub zone: PmiZone,
    pub material: Option<PmiMaterial>,
    /// Primary, secondary and tertiary, as many as it has (at most three).
    pub datums: Vec<PmiDatumRef>,
    /// The toleranced faces or edges, at least one.
    pub items: Vec<PmiItem>,
}

/// The size a `DIMENSIONAL_SIZE` gives, written as its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiSize {
    Diameter,
    Radius,
}

/// What a dimension measures.
#[derive(Clone, Debug, PartialEq)]
pub enum PmiMeasured {
    /// A size of one feature (`DIMENSIONAL_SIZE`), on its faces or edges.
    Size { size: PmiSize, items: Vec<PmiItem> },
    /// One size of two or more like features (`4X Ø6`): a `DIMENSIONAL_SIZE` on a pattern of
    /// features, each feature given by its faces or edges.
    PatternSize { size: PmiSize, features: Vec<Vec<PmiItem>> },
    /// A linear distance between two features (`DIMENSIONAL_LOCATION`, `linear distance`).
    Distance { from: Vec<PmiItem>, to: Vec<PmiItem> },
    /// An angle between two features (`ANGULAR_LOCATION`): the dimension's value and deviations
    /// are radians.
    Angle { from: Vec<PmiItem>, to: Vec<PmiItem> },
}

/// What kind of dimension it is, beside its plain toleranced value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiQualifier {
    /// Basic (ASME) or theoretically exact (ISO): no tolerance of its own.
    Theoretical,
    /// Reference (ASME) or auxiliary (ISO): for information only.
    Auxiliary,
}

/// An ISO 286 tolerance class, `H7` as deviation `H` and grade `7`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PmiFit {
    /// The fundamental deviation's letters: upper case for a hole, lower case for a shaft.
    pub deviation: String,
    /// The tolerance grade (`01`, `0`, `1` to `18`).
    pub grade: String,
}

/// A dimension and its tolerance.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiDimension {
    pub measured: PmiMeasured,
    /// The nominal value: mm, or radians for an angle (more than π for a reflex angle).
    pub value: f64,
    /// The deviations from the nominal, in the value's unit, upper first (`+0.1 / -0.05` is `[0.1, -0.05]`);
    /// none for a dimension the general tolerance covers.
    pub deviations: Option<[f64; 2]>,
    /// Basic or reference; none for a plain dimension.
    pub qualifier: Option<PmiQualifier>,
    /// Its ISO 286 class, for a dimension toleranced by one in place of deviations.
    pub fit: Option<PmiFit>,
    /// The letters of the datum a size's feature also establishes: the size is then written as
    /// one `DIMENSIONAL_SIZE_WITH_DATUM_FEATURE` with its `DATUM`, and frames may name the letters.
    pub datum: Option<String>,
}

/// The record of a [`StepPmi`] a drawn annotation shows, by its place in its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmiShown {
    Datum(usize),
    Tolerance(usize),
    /// A dimension, or the datum its size establishes ([`PmiDimension::datum`]).
    Dimension(usize),
}

/// Lines and filled areas on one plane of the model, in its coordinates, mm.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiMarks {
    /// `x` is the reading direction and the normal points to whoever reads it.
    pub plane: Plane,
    /// Each at least two points.
    pub lines: Vec<Vec<Vec2>>,
    /// The triangles the filled areas are cut into.
    pub areas: Vec<[Vec2; 3]>,
}

/// One annotation as it is drawn, written as a `DRAUGHTING_CALLOUT`.
#[derive(Clone, Debug, PartialEq)]
pub struct PmiCallout {
    /// The annotation's name in the file.
    pub name: String,
    /// What kind of annotation it is, in the words of the CAx-IF recommended practice (`flatness`).
    pub kind: String,
    /// What it says, as plain text (`FCF\w⏥\w0.05`), for a program that compares it with what it shows.
    pub text: String,
    /// How wide its lines are, mm.
    pub width_mm: f64,
    /// Its main plane, with the symbol or the text, then what is not on that plane, as a leader to a
    /// point in front of or behind it. At least one.
    pub marks: Vec<PmiMarks>,
    /// The record it shows; none for an annotation the file has as a drawing only.
    pub shows: Option<PmiShown>,
    /// The faces, edges and vertices it is about, for one that shows no record.
    pub items: Vec<PmiItem>,
}

/// The PMI to write with an export: its records and its drawings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepPmi {
    pub datums: Vec<PmiDatum>,
    pub tolerances: Vec<PmiTolerance>,
    pub dimensions: Vec<PmiDimension>,
    /// The annotations as they are drawn. A read never fills it.
    pub callouts: Vec<PmiCallout>,
}

impl StepPmi {
    /// Whether there is nothing to write.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.datums.is_empty() && self.tolerances.is_empty() && self.dimensions.is_empty() && self.callouts.is_empty()
    }
}

/// The file's own `DATUM` (its entity id) behind each letter of a [`ReadPmi`]: two parts of an
/// assembly may each have a datum A, so the letters alone don't say which one a tolerance names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PmiDatumIds {
    /// The datum each of [`StepPmi::datums`] establishes, in their order; none when the file gives
    /// its datum feature letters but no `DATUM`.
    pub datums: Vec<Option<u64>>,
    /// The datum each of [`StepPmi::dimensions`] establishes, in their order; none for most.
    pub dimensions: Vec<Option<u64>>,
    /// The datums each of [`StepPmi::tolerances`] names, in their order and that of its `datums`.
    pub tolerances: Vec<Vec<u64>>,
    /// Every datum the file ties to a shape aspect of any kind, also one that was left out of
    /// [`StepPmi`]; a tolerance may name a datum that is not here, by its letters alone.
    pub established: BTreeSet<u64>,
}

/// The semantic PMI read from a STEP file, over the bodies it was imported with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadPmi {
    /// Items are indices into the bodies given to the read and their records.
    pub pmi: StepPmi,
    /// Which of the file's datums the records of `pmi` establish and name.
    pub datum_ids: PmiDatumIds,
    /// One line for each record left out, saying which and why.
    pub not_read: Vec<String>,
}

/// Evidence for reviewing a drawn annotation. All numbers are STEP entity ids in one file.
/// A text carries the id of the record that supplied it. Nothing here is an authored value.
#[derive(Debug, Default)]
pub struct CalloutEvidence {
    pub item: u64,
    pub name: String,
    pub occurrences: Vec<u64>,
    pub kinds: Vec<String>,
    pub texts: Vec<CalloutText>,
    pub planes: Vec<u64>,
    pub faces: Vec<u64>,
    pub semantic: Vec<u64>,
    pub missing: Vec<u64>,
}

/// A decoded literal or validation string, with the drawing record it describes.
#[derive(Debug)]
pub struct CalloutText {
    pub owner: u64,
    pub record: u64,
    pub placement: Option<u64>,
    pub source: &'static str,
    pub text: String,
}
