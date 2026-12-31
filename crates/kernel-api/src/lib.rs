//! SolidCraft's kernel interface (`docs/design/kernel-layer.md`).
//!
//! SolidCraft asks a kernel for bodies through one trait, [`Backend`]. A kernel joins SolidCraft
//! through an adapter that implements it; `solidcraft-kernel` is the router that picks which
//! adapter runs each operation, and the rest of the application calls only the router.
//!
//! solidcore's adapter, over `solidcore-ops`, is the one SolidCraft maintains, and the default.
//! Which kernels a build holds is decided at compile time, by features of `solidcraft-kernel`.
//!
//! This crate holds the contract only: the trait, the operations it covers ([`OpKind`]), their
//! inputs, and the typed error every adapter maps its kernel's failures into ([`BackendError`]).
//! The trait comes in families, one module each ([`modelling`]): a family brings its trait over
//! [`Backend`], its inputs and its [`OpKind`]s, solidcore's adapter for it in
//! `crates/kernel/src/backend/<family>.rs`, and the router's entry points in
//! `crates/kernel/src/route/<family>.rs`.
//! It computes nothing but plain reads of the record every kernel and a stub build make the same
//! way: its exact NURBS forms ([`forms`]) and the surface a face lies on ([`brep_values`]). Bodies cross it as the record (`solidcore_record::brep::Brep`),
//! the body format, with the operation's history in the record's indices.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use solidcore_record::brep::Brep;
use solidcore_record::brep::history::History;

/// The display plan a GPU viewport evaluates, as a kernel hands it (`cad-mesh`, which belongs to no
/// kernel; [`held::HeldBody::display_plan`]).
pub use cad_mesh::DisplayPlan;
/// A body's display plan as plain data: what a kernel's display plan hands the application, which
/// it reads through [`DisplayPlan`] and gives back to the kernel to evaluate or move.
pub use cad_mesh::TessPlan;
/// The display mesh, the tolerance a mesher is asked for and the display mesh's facet angle
/// (`cad-mesh`), named here so a build with no kernel crate has them.
pub use cad_mesh::{DISPLAY_ANGLE, Mesh, MeshTolerance};
/// Display paths on a body's faces and the mesh with them (`cad-mesh`), named here so a build
/// without solidcore has them.
pub use cad_mesh::{DisplayGuide, DisplayGuidePoint, GuidedMesh};
/// The kernel-neutral values (points, planes, profiles): `cad-values`, which belongs to no kernel
/// (`docs/design/kernel-layer.md` §3, "The neutral crate").
pub use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
/// The record, the exchange format a body crosses kernels in (`docs/design/kernel-layer.md` §3):
/// a kernel's adapter names records, curves, surfaces and histories through it, and needs no
/// dependency of its own on the record's crate.
pub use solidcore_record as record;
/// A weld bead operation's plain values (`solidcore-weld-values`), named here so a build without
/// solidcore has them.
pub use solidcore_weld_values as bead_values;

pub mod affine;
pub mod asked;
pub mod assembly;
pub mod axes;
pub mod body_values;
pub mod brep_values;
pub mod continuity;
pub mod curves;
pub mod datum;
pub mod developables;
pub mod dxf;
pub mod error;
pub mod eval;
pub mod exact;
pub mod exchange;
pub mod face_debug;
pub mod face_sources;
pub mod face_surface;
pub mod faces;
pub mod fit;
pub mod foot_blend;
pub mod forms;
pub mod fuzz;
pub mod handover;
pub mod hatch;
pub mod heal_preference;
pub mod held;
pub mod history;
pub mod hlr;
pub mod import;
pub mod import_records;
pub mod kernel_case;
pub mod lines;
pub mod look;
pub mod measure;
pub mod mesh_export;
pub mod mesh_fit;
pub mod modelling;
pub mod nets;
/// The values of the operations kernel-api's families do not hold yet, in every build.
pub mod op_values;
pub mod picks;
pub mod pipe;
pub mod place;
pub mod planar;
pub mod points;
pub mod probe;
pub mod profile;
pub mod profiles;
pub mod projection;
pub mod pull_side;
pub mod query;
pub mod refusals;
pub mod regions;
pub mod rigor;
pub mod route;
pub mod runtime;
pub mod sections;
pub mod step_export;
pub mod sweep;
pub mod tessellate;
pub mod threads;
pub mod topology;
pub mod tspline;
pub mod validation;
pub mod watch;

pub use affine::{Affine, AffineRefused, AxisRefusal, LoopPlacement, Matrix, OffsetQuad, SignedArea, SquareFaceLevel};
pub use axes::{AxialPiece, AxisSpread, CommonAxis, SurfaceAxes};
pub use continuity::{Construction, Continuity, ContinuityLevels, NotBuilt, Shipped};
pub use curves::{CurveAt, CurveOrder, CurveRefused, CurveSample, Curves};
pub use datum::{DatumRefused, Datums};
pub use developables::{DevelopRefused, Developables, FlatEdge};
pub use dxf::Dxf;
pub use error::KernelError;
pub use exact::{ExactAssembled, ExactBody, ExactBound, ExactEdge, ExactExported, ExactFace, ExactHistory, ExactKind, ExactUse};
pub use exchange::{Exchange, RecordMarks, StepCrossing, StepRefused, ids_from_marks, set_step_crossing, step_crossing};
pub use foot_blend::FootBlends;
pub use handover::{DefinitionKind, HandedOver, Item, NeutralBody, NotKept, NotKeptReason, neutral};
pub use held::{Certainty, Rigor};
pub use held::{
    ChainAngles, EdgeDatum, EdgeExact, EdgeTaper, FaceExact, HeldBody, HeldClosedLoftSection, HeldCurve, HeldCurveKind, HeldEdge, HeldFace,
    HeldHistory, HeldKernel, HeldLoop, HeldMass, HeldMesh, HeldMorph, HeldPlane, HeldPrismEnds, HeldQueries, HeldRayPick, HeldRegion, HeldShell,
    HeldSplitTool, HeldSurface, HeldToNextEnd, HeldTopology, HeldWall, Imported, RadiusLaw, RunOnColumn, StoredBody, Validity,
};
pub use import::{
    FileMaterial, HealedBody, ImportCheckProgress, ImportCheckRun, ImportCheckStage, ImportCheckWait, ImportHeals, ImportIssue, ImportReport,
    ImportedBody, IssueKind, LeftOut, PartShape, StepImport, StepMetadata, StepNode,
};
pub use import_records::{ImportRecords, KernelForm, NativeRecordBody, RecordBody, RecordMesh, RecordsDigest, SharedRecords, StepReadMode};
pub use kernel_case::KernelCase;
pub use lines::Lines;
pub use measure::{BodyMeasure, MassMeasure, Measures, TopoCounts};
pub use mesh_fit::{MeshFit, MeshFitError};
pub use modelling::{
    Axis2, BoolOp, ChamferCorner, ChamferSide, DraftCorner, EndChamfer, ExtrudeSides, FilletOverflow, FilletTurn, FirstFace, FurtherSide, Modelling,
    OffsetCorners, OffsetKeptApart, OffsetsCross, OneCurve, OtherThere, Primitive, RevolveSides, SharpInside, ShellNotes, ShortSides, SpaceSeg,
    SplitTool, SweptCurve, Taper, ThickWall, TrimKeep, UntrimHoles,
};
pub use nets::{ControlNets, FaceNet, NetCheck, NetRefused};
pub use picks::{CylinderFace, EdgeCircle, EndOpening, FacePicks};
pub use place::{Note, Place, PlaceOn};
pub use planar::{Planar, PlanarRefused};
pub use points::{ClassifiedPoint, Distance, PointNormalFace, PointSetSummary, Points, PointsRefused, UnitNormal};
pub use probe::{BodyProbe, PointMaterial, ProbeHit, Probes, SplineNet, WallQuery, WallRun, WallScan, WallVerdict};
pub use profiles::{ProfileCurve, ProfileRefused, Profiles};
pub use projection::{ProjectionRefused, Projections};
pub use query::{
    AreaPart, AreaPlace, AreaSample, AreaSamples, BodyQueries, FaceHit, FaceSurfaceSample, MembersClosest, OffsetWall, OutlineStretch, Queries,
    QueryRefused, SurfacePoint, TouchingFace, TrimmedFace, WallLimits, WallRelation, WallSide,
};
pub use refusals::{
    CallError, CheckFailure, Checked, DomeRefusal, DomeShape, FailedTest, HealFailure, LipRefusal, NotChecked, OffsetCause, RepairRefusal,
};
pub use regions::{ParallelFace, ParallelFaces, PlanarFaceOn, PlaneDirection, RegionPlace, Regions, SectionRegion};
pub use runtime::{ErrorClass, ErrorCode, FailureCode, Runtime};
pub use sections::{BlendFrame, FramesRefused, Sections, TurnRefusal};
pub use sweep::{Helix, PATH_JOIN, PathSpan, PointPath, PointPiece, RailFit, SpaceBezier, SweepOptions, SweepOrientation, SweepStation};
pub use tessellate::{PlanarFill, TessRefused, Tessellate};
pub use threads::Threads;
pub use topology::{FaceLoop, Topologies, TopologyCounts};
pub use tspline::{TSplineError, TSplines};

/// A kernel's stable name: what build features, the support matrix and reports call it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BackendId(pub &'static str);

impl std::fmt::Display for BackendId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

/// The operations the router sends to a kernel, by family: the body-making calls ([`Modelling`]).
/// The services that read records (queries, meshing, the validity check, import and export)
/// join as families of their own (`docs/design/kernel-layer.md` §2); until then they run on
/// solidcore whichever kernel made the body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    /// An axis-aligned box ([`Primitive::Box`]).
    Box,
    /// A cylinder ([`Primitive::Cylinder`]).
    Cylinder,
    /// A sphere ([`Primitive::Sphere`]).
    Sphere,
    /// A torus ([`Primitive::Torus`]).
    Torus,
    /// A wedge ([`Primitive::Wedge`]).
    Wedge,
    /// Planar regions extruded along their plane's normal ([`Modelling::extrude`]).
    Extrude,
    /// Planar regions turned about an axis ([`Modelling::revolve`]).
    Revolve,
    /// Union, cut or intersection of two bodies ([`Modelling::boolean`]).
    Boolean,
    /// Constant-radius rounds of edges ([`Modelling::fillet`]).
    Fillet,
    /// Equal and unequal chamfers of edges ([`Modelling::chamfer`], [`Modelling::chamfer_sides`]).
    Chamfer,
    /// A body hollowed to a wall ([`Modelling::shell`]).
    Shell,
    /// A sheet thickened into a solid ([`Modelling::thicken`]).
    Thicken,
    /// Faces moved along their normals ([`Modelling::offset_faces`]).
    OffsetFaces,
    /// One face retrimmed on its rigidly moved surface ([`Modelling::transform_face`]).
    TransformFace,
    /// Faces tilted about a neutral plane ([`Modelling::draft`]).
    Draft,
    /// Faces and bodies split by a tool, and surface bodies trimmed ([`Modelling::split_body`],
    /// [`Modelling::split_faces`], [`Modelling::trim_keep`]).
    Split,
    /// A profile swept along a path or a helix ([`Modelling::sweep`], [`Modelling::sweep_helix`]).
    Sweep,
    /// Sections lofted into a solid ([`Modelling::loft`]).
    Loft,
    /// The exchange helpers: a STEP string and a record written as STEP ([`Exchange`]).
    Exchange,
    /// Points and picks: distances, centroids, stored picks, flush contacts ([`Points`]).
    Points,
    /// Exact queries of a body's record ([`Queries`]).
    Query,
    /// Planar helpers: sketch arcs, path turns, section corners, paper strokes ([`Planar`]).
    Planar,
    /// Hatching: line families clipped into marks, pen dots ([`hatch::Hatching`]).
    Hatch,
    /// Planar projection: sketch curves between planes, edges read in a plane, outlines tidied
    /// ([`Projections`]).
    Projection,
    /// Placement maths: affine maps, axes and reaches ([`Affine`]).
    Affine,
    /// Curves queried and splines fitted ([`Curves`]).
    Curves,
    /// Developable surfaces laid flat, and curves carried into the flat by proved cubic pieces
    /// ([`Developables`]).
    Developables,
    /// Screw threads from the catalogue: its series and sizes, the limits of size of every class,
    /// and the tap drills ([`Threads`]).
    Threads,
    /// DXF geometry: paths converted for a file, bounds, scales, entity checks ([`Dxf`]).
    Dxf,
    /// Blend sections: a section's frames from its points, which open sections to turn
    /// ([`Sections`]).
    Sections,
    /// Planar fills: loops and unions of regions filled with triangles ([`Tessellate`]).
    Tessellate,
    /// The kernel's runtime: stopping its work, the code of its last failed call ([`Runtime`]).
    Runtime,
    /// Bodies from profiles of curves in space: revolved, extruded, planar sheets, balls
    /// ([`Profiles`]).
    Profiles,
    /// A face's control net read for a client to show ([`ControlNets`]).
    ControlNets,
    /// A body built face by face from a record taken apart ([`assembly`]).
    Assemble,
    /// Datum constructions: planes, axes and points from planes, lines, points, surfaces and
    /// edges ([`Datums`]).
    Datum,
    /// Bodies measured: volume, area, centre, box, topology counts, inertia and reaches
    /// ([`Measures`]).
    Measure,
    /// A source triangle mesh fitted as a solid, and a damaged one repaired ([`MeshFit`]).
    MeshFit,
    /// T-splines: cages built, read, split and merged, and their sheets ([`TSplines`]).
    #[serde(rename = "tsplines")]
    TSplines,
}

impl OpKind {
    /// Every operation, in the order above.
    pub const ALL: &[OpKind] = &[
        OpKind::Box,
        OpKind::Cylinder,
        OpKind::Sphere,
        OpKind::Torus,
        OpKind::Wedge,
        OpKind::Extrude,
        OpKind::Revolve,
        OpKind::Boolean,
        OpKind::Fillet,
        OpKind::Chamfer,
        OpKind::Shell,
        OpKind::Thicken,
        OpKind::OffsetFaces,
        OpKind::TransformFace,
        OpKind::Draft,
        OpKind::Split,
        OpKind::Sweep,
        OpKind::Loft,
        OpKind::Exchange,
        OpKind::Points,
        OpKind::Query,
        OpKind::Planar,
        OpKind::Hatch,
        OpKind::Projection,
        OpKind::Affine,
        OpKind::Curves,
        OpKind::Developables,
        OpKind::Threads,
        OpKind::Dxf,
        OpKind::Sections,
        OpKind::Tessellate,
        OpKind::Runtime,
        OpKind::Profiles,
        OpKind::ControlNets,
        OpKind::Assemble,
        OpKind::Datum,
        OpKind::Measure,
        OpKind::MeshFit,
        OpKind::TSplines,
    ];

    /// The operation's stable name, as the support matrix and route files spell it.
    pub const fn name(self) -> &'static str {
        match self {
            OpKind::Box => "box",
            OpKind::Cylinder => "cylinder",
            OpKind::Sphere => "sphere",
            OpKind::Torus => "torus",
            OpKind::Wedge => "wedge",
            OpKind::Extrude => "extrude",
            OpKind::Revolve => "revolve",
            OpKind::Boolean => "boolean",
            OpKind::Fillet => "fillet",
            OpKind::Chamfer => "chamfer",
            OpKind::Shell => "shell",
            OpKind::Thicken => "thicken",
            OpKind::OffsetFaces => "offset_faces",
            OpKind::TransformFace => "transform_face",
            OpKind::Draft => "draft",
            OpKind::Split => "split",
            OpKind::Sweep => "sweep",
            OpKind::Loft => "loft",
            OpKind::Exchange => "exchange",
            OpKind::Points => "points",
            OpKind::Query => "query",
            OpKind::Planar => "planar",
            OpKind::Hatch => "hatch",
            OpKind::Projection => "projection",
            OpKind::Affine => "affine",
            OpKind::Curves => "curves",
            OpKind::Developables => "developables",
            OpKind::Threads => "threads",
            OpKind::Dxf => "dxf",
            OpKind::Sections => "sections",
            OpKind::Tessellate => "tessellate",
            OpKind::Runtime => "runtime",
            OpKind::Profiles => "profiles",
            OpKind::ControlNets => "control_nets",
            OpKind::Assemble => "assemble",
            OpKind::Datum => "datum",
            OpKind::Measure => "measure",
            OpKind::MeshFit => "mesh_fit",
            OpKind::TSplines => "tsplines",
        }
    }

    /// The operation a primitive is.
    pub const fn of_primitive(p: &Primitive) -> OpKind {
        match p {
            Primitive::Box { .. } => OpKind::Box,
            Primitive::Cylinder { .. } => OpKind::Cylinder,
            Primitive::Sphere { .. } => OpKind::Sphere,
            Primitive::Torus { .. } => OpKind::Torus,
            Primitive::Wedge { .. } => OpKind::Wedge,
        }
    }
}

/// Whether a kernel takes an operation, asked before any conversion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Support {
    /// The kernel takes the operation.
    Yes,
    /// The kernel doesn't take the operation; it stays on another kernel.
    No,
    /// Taken only in part; the reason says which part.
    Some(String),
}

/// A body as it leaves a kernel: its record in canonical order, and the operation's history over
/// its operands in the record's indices (`None` where the kernel can't report it exactly).
#[derive(Clone, Debug)]
pub struct Exported {
    /// The body's record, in canonical order.
    pub record: Brep,
    /// The operation's history over its operands, in the record's indices.
    pub history: Option<History>,
}

/// Why a kernel didn't make a body, in words every kernel's failures map into. The router turns
/// it into the application's error, so the user reads the same kind of message whichever kernel
/// ran.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum BackendError {
    /// The input is wrong whatever the kernel: not finite, out of range, an open profile, an
    /// index past its list.
    #[error("invalid input: {0}")]
    Invalid(String),
    /// This kernel doesn't build this (yet), and knows it: never a defect. Says what isn't supported
    /// by its kind, without the model's names or sizes: failures are grouped by these words
    /// ([`ErrorCode::unsupported`]).
    #[error("not supported yet: {0}")]
    Unsupported(String),
    /// A size too large for the geometry around it, with the largest size that builds where the
    /// kernel names one.
    #[error("{why}")]
    TooLarge {
        /// What was too large, in words.
        why: String,
        /// The largest size that builds, where the kernel names one.
        largest: Option<f64>,
    },
    /// No room: an inward offset leaves none, walls touch, a wall folds. A round or chamfer too
    /// large for its faces is [`BackendError::TooLarge`], whose size the user is offered.
    #[error("{why}")]
    NoRoom {
        /// Where there was no room, in words.
        why: String,
        /// The largest size that builds, where the kernel names one.
        largest: Option<f64>,
    },
    /// A numerical step failed: no convergence, a singular system.
    #[error("{0}")]
    Numerical(String),
    /// The kernel made something, and it fails the shared check.
    #[error("{0}")]
    InvalidResult(String),
    /// The kernel's own defect: it takes this input and should have done it. In plain words, what
    /// failed ("the round's corner at the top edge did not close"), never only the name of a routine:
    /// the user reads them, and a report carries them. A panic is [`BackendError::Internal`].
    #[error("{whose}{0}", whose = KERNEL_FAULT)]
    Fault(String),
    /// The operation reached the most work the kernel lets one call do. It says nothing of the input:
    /// not refused, not unsupported, and not known to be a defect.
    #[error("{}", out_of_work(*.op, *.allowed))]
    OutOfWork {
        /// The operation asked for.
        op: OpKind,
        /// How much work one call may do, in the kernel's own units. The words name it, so a report
        /// shows whether the limit is too low.
        allowed: u64,
    },
    /// The operation failed for a reason the kernel doesn't sort into the kinds above.
    #[error("{0}")]
    Failed(String),
    /// The contact query could not prove whether the bodies meet.
    #[error("{0}")]
    ContactUndecided(String),
    /// Stopped by the cancel token.
    #[error("{0} cancelled")]
    Cancelled(String),
    /// The kernel panicked, and the panic was caught.
    #[error("{0}")]
    Internal(String),
    /// A record the kernel's own form can't hold, or a form that doesn't export as a record.
    #[error("{0}")]
    Exchange(String),
    /// Another of these errors, in the same words, with where it happened. Code that asks for an
    /// error's kind asks [`BackendError::kind`], or it misses the one in here.
    #[error("{error}")]
    Located {
        /// The error itself.
        error: Box<BackendError>,
        /// Where: empty where the kernel doesn't know. A cancel or a caught panic has no place.
        at: Vec<Place>,
    },
}

/// How the words of a [`BackendError::Fault`] start: what a reader of a failure's words knows it by.
pub const KERNEL_FAULT: &str = "a fault in the kernel: ";

/// What the words of every [`BackendError::OutOfWork`] say, for a reader that has only the words.
pub const NEEDS_MORE_WORK: &str = "needs more work than the kernel allows one operation";

/// The words of [`BackendError::OutOfWork`], with what may help where that is known for `op`.
fn out_of_work(op: OpKind, allowed: u64) -> String {
    let (what, hint) = match op {
        OpKind::Fillet => ("the fillet", ". Try fewer edges in one fillet"),
        OpKind::Chamfer => ("the chamfer", ". Try fewer edges in one chamfer"),
        OpKind::Boolean => ("the boolean", ""),
        OpKind::Shell => ("the shell", ""),
        OpKind::Draft => ("the draft", ""),
        OpKind::Split => ("the split", ""),
        OpKind::Sweep => ("the sweep", ""),
        OpKind::Loft => ("the loft", ""),
        _ => ("this operation", ""),
    };
    format!("{what} {NEEDS_MORE_WORK} (the limit is {allowed} units){hint}")
}

impl BackendError {
    /// The error itself, without its place ([`BackendError::Located`]): what to match a kind on.
    #[must_use]
    pub fn kind(&self) -> &BackendError {
        let mut kind = self;
        while let BackendError::Located { error, .. } = kind {
            kind = error;
        }
        kind
    }

    /// [`BackendError::kind`] by value.
    #[must_use]
    pub fn into_kind(self) -> BackendError {
        let mut kind = self;
        while let BackendError::Located { error, .. } = kind {
            kind = *error;
        }
        kind
    }

    /// Where it happened, the first place the one to show first; empty where the kernel doesn't
    /// know.
    #[must_use]
    pub fn places(&self) -> &[Place] {
        let mut error = self;
        while let BackendError::Located { error: inner, at } = error {
            if !at.is_empty() {
                return at;
            }
            error = inner;
        }
        &[]
    }
}

/// One kernel, as SolidCraft uses it, implemented by its adapter.
///
/// The router holds each compiled-in adapter in a closed enum, so a build with solidcore only
/// makes exactly the call it would make without the router.
///
/// A body is the kernel's own form ([`Backend::Form`]); it enters as the record
/// ([`Backend::import`]) and leaves as the record with its history ([`Backend::export`]). A
/// kernel that can't write the record's canonical order itself takes and gives bodies in memory
/// as exact bodies instead ([`Backend::import_exact`], [`Backend::export_exact`]), which solidcore
/// assembles into the record: no body crosses as a file.
///
/// What a kernel does is in families, one trait over this one for each, in its own module:
/// [`Modelling`], the body-making operations. A family names its operations in [`OpKind`], so
/// [`Backend::supports`] and the kernel support matrix (`docs/kernel-support.md`) list them.
pub trait Backend: Send + Sync + 'static {
    /// The kernel's own body.
    type Form: Send + Sync + 'static;
    /// The kernel's own error, sorted into [`BackendError`] for the application.
    type Error: std::error::Error + Into<BackendError>;

    /// The kernel's stable name.
    const ID: BackendId;

    /// The kernel's version, told apart from other builds of it.
    fn version(&self) -> &'static str;

    /// Whether this kernel takes `op` at all.
    fn supports(&self, op: OpKind) -> Support;

    /// The record as the kernel's form.
    fn import(&self, record: &Brep) -> Result<Self::Form, Self::Error>;
    /// The form as a record in canonical order, with the history that made it.
    fn export(&self, form: &Self::Form) -> Result<Exported, Self::Error>;

    /// Whether the router hands this kernel bodies as exact bodies ([`Backend::import_exact`])
    /// rather than as the record ([`Backend::import`]).
    fn takes_exact(&self) -> bool {
        false
    }
    /// The exact body as the kernel's form, for a kernel that takes bodies that way
    /// ([`Backend::takes_exact`]): `None` for one that takes the record.
    fn import_exact(&self, _body: &ExactBody) -> Option<Result<Self::Form, Self::Error>> {
        None
    }
    /// The form as an exact body with the history that made it, which the router assembles into
    /// the record: `None` for a kernel that gives the record itself ([`Backend::export`]).
    fn export_exact(&self, _form: &Self::Form) -> Option<Result<ExactExported, Self::Error>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    #[test]
    fn every_operation_has_its_own_name() {
        let mut names: Vec<&str> = OpKind::ALL.iter().map(|k| k.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), OpKind::ALL.len());
    }

    #[test]
    fn operation_names_are_their_serde_names() {
        for &k in OpKind::ALL {
            assert_eq!(serde_json::to_string(&k).ok(), Some(format!("\"{}\"", k.name())));
        }
    }

    #[test]
    fn primitives_name_their_operation() {
        let o = Vec3::new(0.0, 0.0, 0.0);
        assert_eq!(OpKind::of_primitive(&Primitive::Box { a: o, b: o }), OpKind::Box);
        assert_eq!(OpKind::of_primitive(&Primitive::Sphere { center: o, radius: 1.0 }), OpKind::Sphere);
        assert_eq!(OpKind::of_primitive(&Primitive::Torus { center: o, major: 2.0, minor: 1.0 }), OpKind::Torus);
        assert_eq!(OpKind::of_primitive(&Primitive::Cylinder { base: o, axis: o, radius: 1.0, height: 1.0 }), OpKind::Cylinder);
        assert_eq!(OpKind::of_primitive(&Primitive::Wedge { corner: o, size: o, top_x: [0.0; 2], top_z: [0.0, 1.0] }), OpKind::Wedge);
    }

    #[test]
    fn bool_op_keeps_its_saved_names() {
        assert_eq!(serde_json::to_string(&BoolOp::Cut).ok().as_deref(), Some("\"cut\""));
        assert_eq!(serde_json::from_str::<BoolOp>("\"intersect\"").ok(), Some(BoolOp::Intersect));
    }
}
