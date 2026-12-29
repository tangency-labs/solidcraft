// Written for solidcorex. Apache-2.0.
//! The structure of a body record (research 86 §7, `IS2`): everything [`Brep::validate`] can
//! say without evaluating a curve or a surface.
//!
//! The mapping ([`crate::record`]) read every field; this checks what the fields mean:
//! counts against a budget, geometry records (radii, frames' numbers, knot vectors, weights,
//! nesting), parameter intervals against their natural ranges, references, loops, regions and
//! shells, each edge's list of uses, and the canonical order of every table. It computes no
//! geometry: that a frame is orthonormal, an edge lies on its faces or the topology closes is
//! what the builder ([`crate::build`]) checks with the kernel's constructors.
//!
//! The checks run in the pin's order, so a record with several defects is refused for the same
//! first one. A [`StructureError`] names the entity ([`Site`]) and a typed [`StructureCause`],
//! where the pin gives text.
//!
//! The canonical order and the per-edge use lists are redundant with the loops (a loop says
//! which edges a face uses). They are checked rather than trusted: a record whose lists
//! disagree with its loops is corrupt, and `scx` ids are positions, so a record in another order
//! would open with ids other than the ones it names.

mod blend;
mod geometry;
mod sweep;
mod topology;

use core::fmt;

use scx_num::error::ErrorKind;

use super::{Brep, Curve, Surface};

pub use blend::{BlendWhy, MAX_BLEND_DEPTH};
pub use sweep::SweepWhy;

/// The most items (records, points, knots, uses) a record from outside is taken to hold.
pub const MAX_ITEMS: usize = 4_000_000;
/// The most shells a body may hold.
pub const MAX_SHELLS: usize = 1024;
/// The most nested geometry edges, the root at depth zero.
pub const MAX_DEPTH: usize = 16;
/// The highest spline degree.
pub const MAX_SPLINE_DEGREE: usize = 16;
/// The most control points one spline direction may carry (the pin's `MAX_SPLINE_CONTROLS`,
/// raised from 4096 by #25446 so a STEP spline of that many reads and saves).
pub const MAX_SPLINE_CONTROLS: usize = 131_072;

/// Where in the body a defect is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site {
    /// The body as a whole: its tolerance and counts.
    Body,
    /// A region, by position.
    Region(u32),
    /// A shell, by position.
    Shell(u32),
    /// A face, by position.
    Face(u32),
    /// A loop of a face.
    Loop {
        /// The face.
        face: u32,
        /// The loop.
        r#loop: u32,
    },
    /// An oriented edge of a loop.
    Use {
        /// The face.
        face: u32,
        /// The loop.
        r#loop: u32,
        /// The position in the loop.
        position: u32,
    },
    /// An edge, by position.
    Edge(u32),
    /// A vertex, by position.
    Vertex(u32),
}

impl Site {
    /// The kind of entity the site is, in words.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Body => "the body",
            Self::Region(_) => "a region",
            Self::Shell(_) => "a shell",
            Self::Face(_) => "a face",
            Self::Loop { .. } => "a loop",
            Self::Use { .. } => "an oriented edge of a loop",
            Self::Edge(_) => "an edge",
            Self::Vertex(_) => "a vertex",
        }
    }
}

/// The site by kind and position, as a message names it: `face 8`, `loop 0 of face 8`,
/// `use 2 of loop 0 of face 8`, `edge 13`.
impl fmt::Display for Site {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Body => f.write_str("the body"),
            Self::Region(i) => write!(f, "region {i}"),
            Self::Shell(i) => write!(f, "shell {i}"),
            Self::Face(i) => write!(f, "face {i}"),
            Self::Loop { face, r#loop: lp } => write!(f, "loop {lp} of face {face}"),
            Self::Use {
                face,
                r#loop: lp,
                position,
            } => write!(f, "use {position} of loop {lp} of face {face}"),
            Self::Edge(i) => write!(f, "edge {i}"),
            Self::Vertex(i) => write!(f, "vertex {i}"),
        }
    }
}

/// A table, for the canonical-order cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    /// Shells.
    Shells,
    /// Faces.
    Faces,
    /// Edges.
    Edges,
    /// Vertices.
    Vertices,
}

impl Table {
    /// The table's entities, in words.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Shells => "shells",
            Self::Faces => "faces",
            Self::Edges => "edges",
            Self::Vertices => "vertices",
        }
    }
}

/// A body record that is not well formed: where, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructureError {
    /// The entity.
    pub site: Site,
    /// Why.
    pub cause: StructureCause,
}

impl StructureError {
    pub(crate) const fn at(site: Site, cause: StructureCause) -> Self {
        Self { site, cause }
    }

    /// What the caller does next: the cause's kind.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        self.cause.kind()
    }

    /// The cause's stable name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.cause.name()
    }
}

impl fmt::Display for StructureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "body record not well formed at {}: {}",
            self.site.name(),
            self.cause
        )
    }
}

impl std::error::Error for StructureError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

/// Why a record is not well formed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StructureCause {
    /// A tolerance not finite, not above 0 or past 1000 mm.
    Tolerance,
    /// A coordinate or knot not finite or past 1e12 in size.
    Coordinate,
    /// A radius not finite or outside 1e-12 to 1e12.
    Radius,
    /// A cone's radius negative or half angle not under a right angle.
    ConeDimensions,
    /// A torus's tube start not finite or past a turn.
    TubeStart,
    /// A torus whose tube reaches its axis, with no form to compute it from.
    RingTorus,
    /// A line whose two points are one.
    CollapsedLine,
    /// A polyline of fewer than two points.
    ShortPolyline,
    /// A polyline segment of no length.
    CollapsedSegment,
    /// A spline whose degree or size is out of bounds.
    SplineShape,
    /// Knots that decrease.
    UnorderedKnots,
    /// A spline with no domain.
    EmptyDomain,
    /// A knot repeated more than degree + 1 times.
    KnotMultiplicity,
    /// A rational weight below 1e-12.
    Weight,
    /// A surface net whose rows differ in length.
    RaggedNet,
    /// Geometry nested past [`MAX_DEPTH`]. Exhausted.
    Depth,
    /// An intersection curve's tolerance not finite or outside 0 to 1000.
    IntersectionTolerance,
    /// An intersection curve's leader that is not a polyline or a spline.
    IntersectionLeader,
    /// A form that is not a spline.
    FormNotNurbs,
    /// A form on a kind that has none.
    FormOnWrongKind,
    /// A circle, ellipse, cylinder, cone, sphere, ball patch, torus, revolution, blend or sweep
    /// without its form: the label is only a name for the form.
    LabelWithoutForm,
    /// An interval with min not below max.
    EmptyInterval,
    /// An interval of a periodic parameter longer than a turn.
    PastATurn,
    /// An interval outside the natural domain.
    OutsideDomain,
    /// More items than [`MAX_ITEMS`] (or the budget given). Exhausted.
    Budget,
    /// No shells, or more than [`MAX_SHELLS`].
    ShellCount,
    /// No regions, or more than the shells allow.
    RegionCount,
    /// An index past its table.
    Reference,
    /// The infinite region marked a void.
    InfiniteVoid,
    /// A shell listed twice in one region.
    ShellListedTwice,
    /// A bounded region's outer shell that is not a face shell.
    OuterShellNotFaces,
    /// A bounded region with no shells.
    NoOuterShell,
    /// A shell with no faces or edges.
    EmptyShell,
    /// A wire edge a face uses.
    WireEdgeUsed,
    /// A face used by other than one or two oriented faces.
    FaceUses,
    /// A face's two oriented faces in one shell, or both the same way.
    FaceSides,
    /// A face whose first loop is not an edge loop.
    OuterLoopNotEdges,
    /// A loop of no edges.
    EmptyLoop,
    /// A loop whose edges do not run end to end.
    DisconnectedLoop,
    /// A loop that does not return to its start.
    OpenLoop,
    /// A pcurve with no interval, or one that differs from its edge's.
    PcurveInterval,
    /// A closed shell that does not bound two regions and enclose one, or another that does not
    /// lie in one.
    ShellRegions {
        /// The shell is closed.
        closed: bool,
    },
    /// A table not in first-appearance order.
    Order(Table),
    /// An edge whose use list does not name its uses.
    UseList,
    /// An edge whose first listed use is not the first met.
    PrimaryUse,
    /// A listed use that is not a use of the edge, or is listed twice.
    UseMismatch,
    /// A blend definition that is not well formed.
    Blend {
        /// The field, as a path (`definition.leader`).
        field: &'static str,
        /// Why.
        why: BlendWhy,
    },
    /// A sweep definition that is not well formed.
    Sweep(SweepWhy),
}

impl StructureCause {
    /// What the caller does next.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::Depth | Self::Budget => ErrorKind::Exhausted,
            _ => ErrorKind::Refused,
        }
    }

    /// The cause's stable name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Tolerance => "tolerance",
            Self::Coordinate => "coordinate",
            Self::Radius => "radius",
            Self::ConeDimensions => "cone_dimensions",
            Self::TubeStart => "tube_start",
            Self::RingTorus => "ring_torus",
            Self::CollapsedLine => "collapsed_line",
            Self::ShortPolyline => "short_polyline",
            Self::CollapsedSegment => "collapsed_segment",
            Self::SplineShape => "spline_shape",
            Self::UnorderedKnots => "unordered_knots",
            Self::EmptyDomain => "empty_domain",
            Self::KnotMultiplicity => "knot_multiplicity",
            Self::Weight => "weight",
            Self::RaggedNet => "ragged_net",
            Self::Depth => "depth",
            Self::IntersectionTolerance => "intersection_tolerance",
            Self::IntersectionLeader => "intersection_leader",
            Self::FormNotNurbs => "form_not_nurbs",
            Self::FormOnWrongKind => "form_on_wrong_kind",
            Self::LabelWithoutForm => "label_without_form",
            Self::EmptyInterval => "empty_interval",
            Self::PastATurn => "past_a_turn",
            Self::OutsideDomain => "outside_domain",
            Self::Budget => "budget",
            Self::ShellCount => "shell_count",
            Self::RegionCount => "region_count",
            Self::Reference => "reference",
            Self::InfiniteVoid => "infinite_void",
            Self::ShellListedTwice => "shell_listed_twice",
            Self::OuterShellNotFaces => "outer_shell_not_faces",
            Self::NoOuterShell => "no_outer_shell",
            Self::EmptyShell => "empty_shell",
            Self::WireEdgeUsed => "wire_edge_used",
            Self::FaceUses => "face_uses",
            Self::FaceSides => "face_sides",
            Self::OuterLoopNotEdges => "outer_loop_not_edges",
            Self::EmptyLoop => "empty_loop",
            Self::DisconnectedLoop => "disconnected_loop",
            Self::OpenLoop => "open_loop",
            Self::PcurveInterval => "pcurve_interval",
            Self::ShellRegions { .. } => "shell_regions",
            Self::Order(_) => "order",
            Self::UseList => "use_list",
            Self::PrimaryUse => "primary_use",
            Self::UseMismatch => "use_mismatch",
            Self::Blend { .. } => "blend",
            Self::Sweep(_) => "sweep",
        }
    }
}

impl fmt::Display for StructureCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tolerance => f.write_str("a tolerance is finite, above 0 and at most 1000 mm"),
            Self::Coordinate => f.write_str("a coordinate is finite and at most 1e12 in size"),
            Self::Radius => f.write_str("a radius is finite and within 1e-12 to 1e12"),
            Self::ConeDimensions => {
                f.write_str("a cone has a radius of 0 or more and a half angle under a right angle")
            }
            Self::TubeStart => f.write_str("a torus's tube start is finite and within a turn"),
            Self::RingTorus => {
                f.write_str("a torus with no form has its major radius past its minor")
            }
            Self::CollapsedLine => f.write_str("a line's two points differ"),
            Self::ShortPolyline => f.write_str("a polyline has two points or more"),
            Self::CollapsedSegment => f.write_str("a polyline segment has length"),
            Self::SplineShape => f.write_str("a spline's degree and size are within bounds"),
            Self::UnorderedKnots => f.write_str("knots do not decrease"),
            Self::EmptyDomain => f.write_str("a spline has a domain"),
            Self::KnotMultiplicity => f.write_str("no knot repeats more than degree + 1 times"),
            Self::Weight => f.write_str("a rational weight is at least 1e-12"),
            Self::RaggedNet => f.write_str("every row of a net has the same length"),
            Self::Depth => write!(f, "geometry nests past {MAX_DEPTH} levels"),
            Self::IntersectionTolerance => {
                f.write_str("an intersection curve's tolerance is finite, 0 to 1000")
            }
            Self::IntersectionLeader => {
                f.write_str("an intersection curve's leader is a polyline or a spline")
            }
            Self::FormNotNurbs => f.write_str("a form is a spline"),
            Self::FormOnWrongKind => f.write_str("this kind has no form"),
            Self::LabelWithoutForm => {
                f.write_str("this kind is a label for its form, which is absent")
            }
            Self::EmptyInterval => f.write_str("an interval has its minimum below its maximum"),
            Self::PastATurn => f.write_str("a periodic interval is at most a turn"),
            Self::OutsideDomain => f.write_str("an interval lies within its natural domain"),
            Self::Budget => f.write_str("the record holds more items than the budget"),
            Self::ShellCount => f.write_str("a body has one to 1024 shells"),
            Self::RegionCount => {
                f.write_str("a body has regions, at most two per shell and the infinite one")
            }
            Self::Reference => f.write_str("an index is past its table"),
            Self::InfiniteVoid => f.write_str("the infinite region is not a void"),
            Self::ShellListedTwice => f.write_str("a region lists a shell once"),
            Self::OuterShellNotFaces => f.write_str("an outer shell is a face shell"),
            Self::NoOuterShell => f.write_str("a bounded region has an outer shell"),
            Self::EmptyShell => f.write_str("a shell is not empty"),
            Self::WireEdgeUsed => f.write_str("a wire edge is used by no face"),
            Self::FaceUses => f.write_str("a face is used by one or two oriented faces"),
            Self::FaceSides => {
                f.write_str("a face's two uses are in two shells, facing opposite ways")
            }
            Self::OuterLoopNotEdges => f.write_str("a face's first loop is an edge loop"),
            Self::EmptyLoop => f.write_str("a loop has edges"),
            Self::DisconnectedLoop => f.write_str("a loop's edges run end to end"),
            Self::OpenLoop => f.write_str("a loop returns to its start"),
            Self::PcurveInterval => f.write_str("a pcurve runs over its edge's interval"),
            Self::ShellRegions { closed: true } => {
                f.write_str("a closed shell bounds two regions and encloses one")
            }
            Self::ShellRegions { closed: false } => {
                f.write_str("an open, wire or vertex shell lies in one region")
            }
            Self::Order(t) => write!(f, "{} are in first-appearance order", t.name()),
            Self::UseList => f.write_str("an edge lists exactly its uses"),
            Self::PrimaryUse => f.write_str("an edge's first listed use is its first met"),
            Self::UseMismatch => f.write_str("each listed use is a use of the edge, once"),
            Self::Blend { field, why } => write!(f, "{field}: {why}"),
            Self::Sweep(why) => write!(f, "sweep: {why}"),
        }
    }
}

impl std::error::Error for StructureCause {}

impl Brep {
    /// Whether the record is well formed, for a record from outside: every check below, within
    /// [`MAX_ITEMS`] items so hostile input is bounded before anything walks it.
    ///
    /// # Errors
    ///
    /// The first [`StructureError`] met, in the order the pin's `Brep::validate` meets them.
    pub fn validate(&self) -> Result<(), StructureError> {
        self.validate_within(MAX_ITEMS)
    }

    /// [`Brep::validate`] within `items` items: a record the caller built itself is checked with
    /// `usize::MAX`.
    ///
    /// # Errors
    ///
    /// As [`Brep::validate`].
    pub fn validate_within(&self, items: usize) -> Result<(), StructureError> {
        geometry::check(self, items)?;
        topology::check(self, true)
    }

    /// [`Brep::validate`] but for where each shell sits among the regions: what a build as
    /// sheets reads, which places every shell in the outside region itself.
    ///
    /// # Errors
    ///
    /// As [`Brep::validate`], never [`StructureCause::ShellRegions`].
    pub(crate) fn validate_sheets(&self) -> Result<(), StructureError> {
        geometry::check(self, MAX_ITEMS)?;
        topology::check(self, false)
    }
}

impl Curve {
    /// The structure of one curve record (as an edge's), counted against `items`.
    ///
    /// # Errors
    ///
    /// The first [`StructureError`] met, at [`Site::Body`].
    pub fn validate(&self, items: usize) -> Result<(), StructureError> {
        geometry::curve_alone(self, items)
    }
}

impl Surface {
    /// The structure of one surface record (as a face's own surface, a label needing a form
    /// not being asked here), counted against `items`.
    ///
    /// # Errors
    ///
    /// The first [`StructureError`] met, at [`Site::Body`].
    pub fn validate(&self, items: usize) -> Result<(), StructureError> {
        geometry::surface_alone(self, items)
    }
}
