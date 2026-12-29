//! SolidCraft's kernel interface (`docs/design/kernel-layer.md`).
//!
//! A body is held in its kernel's own form behind [`HeldBody`], and a kernel built outside this
//! tree makes bodies through [`HeldKernel`]; `solidcraft-kernel` is the router the rest of the
//! application calls. This crate holds the contract only: those traits, the operations
//! ([`OpKind`]) and their inputs, the typed error every kernel maps its failures into
//! ([`BackendError`]), the history an operation reports ([`history`]) and simple results. It
//! computes nothing and names no kernel's types; a body crosses between kernels in scx's neutral
//! model or as STEP ([`handover`]).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// The kernel-neutral values (points, planes, profiles): `solidcraft-values` (today `cad-values`), which belongs to no kernel
/// (`docs/design/kernel-layer.md` §3, "The neutral crate").
pub use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

pub mod affine;
pub mod curves;
pub mod developables;
pub mod dxf;
pub mod exchange;
pub mod face_debug;
pub mod faces;
pub mod foot_blend;
pub mod handover;
pub mod hatch;
pub mod held;
pub mod history;
pub mod lines;
pub mod location;
pub mod modelling;
/// Path sampling, sweep and junction geometry behind a pipe feature ([`pipe::PipeGeometry`]).
pub mod pipe;
pub mod planar;
pub mod points;
pub mod probe;
pub mod profiles;
pub mod projection;
pub mod pull_side;
pub mod query;
pub mod regions;
pub mod runtime;
pub mod sections;
pub mod sweep;
pub mod tessellate;
pub mod threads;
pub mod topology;
pub mod tspline;

pub use affine::{AffineRefused, AxisRefusal, LoopPlacement, Matrix, OffsetQuad, SignedArea, SquareFaceLevel};
pub use curves::{CurveRefused, CurveSample};
pub use developables::DevelopRefused;
pub use exchange::StepRefused;
pub use handover::{DefinitionKind, HandedOver, Handover, Item, NeutralBody, NotKept, NotKeptReason, StepBody, hand_over, hand_to, neutral};
pub use held::{Certainty, Rigor};
pub use held::{
    EdgeTaper, HeldBody, HeldCurve, HeldCurveKind, HeldEdge, HeldFace, HeldHistory, HeldKernel, HeldLoop, HeldMass, HeldMesh, HeldMorph, HeldPlane,
    HeldRegion, HeldShell, HeldSplitTool, HeldSurface, HeldTopology, RadiusLaw, StoredBody, Validity,
};
pub use modelling::{
    Axis2, BoolOp, ChamferCorner, ChamferSide, ChamfersMeet, DraftCorner, EndChamfer, ExtrudeSides, FilletOverflow, FilletTurn, FirstFace,
    FurtherSide, OffsetCorners, OffsetKeptApart, OffsetsCross, OneCurve, OtherThere, Primitive, RevolveSides, RoundEnd, ShortSides, SpaceSeg,
    SplitTool, SweptCurve, Taper, ThickWall, TrimKeep, UntrimHoles, UntrimOuter,
};
pub use planar::PlanarRefused;
pub use points::{BodyGap, ClassifiedPoint, Distance, Penetration, PointNormalFace, PointSetSummary, PointsRefused, UnitNormal};
pub use probe::{BodyProbe, PointMaterial, ProbeHit, SplineNet, WallQuery, WallRun, WallScan, WallVerdict};
pub use profiles::{ProfileCurve, ProfileRefused};
pub use projection::ProjectionRefused;
pub use query::{
    AreaSample, AreaSamples, AxialExtent, FaceHit, FaceSurfaceSample, MembersClosest, OffsetWall, OutlineStretch, PointClass, QueryRefused,
    SurfacePoint, TouchingFace, TrimmedFace, WallLimits, WallRelation, WallSide,
};
pub use regions::{ParallelFace, ParallelFaces, PlanarFaceOn, PlaneDirection, RegionPlace, SectionRegion};
pub use runtime::{ErrorClass, FailureCode};
pub use sections::{BlendFrame, FramesRefused, TurnRefusal};
pub use sweep::{Helix, PATH_JOIN, PathSpan, PointPath, PointPiece, RailFit, SpaceSpan, SweepOptions, SweepOrientation};
pub use tessellate::{PlanarFill, TessRefused};
pub use topology::{FaceLoop, TopologyCounts};
pub use tspline::TSplineError;

/// A kernel's stable name: what build features, the support matrix and reports call it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BackendId(pub &'static str);

impl std::fmt::Display for BackendId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

/// The operations the router sends to a kernel: the body-making calls, then the services
/// (queries, exchange, the planar and placement helpers).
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
    /// Planar regions extruded along their plane's normal.
    Extrude,
    /// Planar regions turned about an axis.
    Revolve,
    /// Union, cut or intersection of two bodies.
    Boolean,
    /// Constant-radius rounds of edges.
    Fillet,
    /// Equal and unequal chamfers of edges.
    Chamfer,
    /// A body hollowed to a wall.
    Shell,
    /// A sheet thickened into a solid.
    Thicken,
    /// Faces moved along their normals.
    OffsetFaces,
    /// One face retrimmed on its rigidly moved surface.
    TransformFace,
    /// Faces tilted about a neutral plane.
    Draft,
    /// Faces and bodies split by a tool, and surface bodies trimmed.
    Split,
    /// A profile swept along a path or a helix.
    Sweep,
    /// Sections lofted into a solid.
    Loft,
    /// The exchange helpers: a STEP string and a body written as STEP.
    Exchange,
    /// Points and picks: distances, centroids, stored picks, flush contacts.
    Points,
    /// Exact queries of a body.
    Query,
    /// Planar helpers: sketch arcs, path turns, section corners, paper strokes.
    Planar,
    /// Hatching: line families clipped into marks, pen dots.
    Hatch,
    /// Planar projection: sketch curves between planes, edges read in a plane, outlines tidied.
    Projection,
    /// Placement maths: affine maps, axes and reaches.
    Affine,
    /// Curves queried and splines fitted.
    Curves,
    /// Developable surfaces laid flat, and curves carried into the flat by proved cubic pieces.
    Developables,
    /// Screw threads from the catalogue: its series and sizes, the limits of size of every class,
    /// and the tap drills.
    Threads,
    /// DXF geometry: paths converted for a file, bounds, scales, entity checks.
    Dxf,
    /// Blend sections: a section's frames from its points, which open sections to turn.
    Sections,
    /// Planar fills: loops and unions of regions filled with triangles.
    Tessellate,
    /// The kernel's runtime: stopping its work, the code of its last failed call.
    Runtime,
    /// Bodies from profiles of curves in space: revolved, extruded, planar sheets, balls.
    Profiles,
}

impl OpKind {
    /// Every operation, in the order above.
    pub const ALL: &[OpKind] = &[
        OpKind::Box,
        OpKind::Cylinder,
        OpKind::Sphere,
        OpKind::Torus,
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
    ];

    /// The operation's stable name, as the support matrix and route files spell it.
    pub const fn name(self) -> &'static str {
        match self {
            OpKind::Box => "box",
            OpKind::Cylinder => "cylinder",
            OpKind::Sphere => "sphere",
            OpKind::Torus => "torus",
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
        }
    }

    /// The operation a primitive is.
    pub const fn of_primitive(p: &Primitive) -> OpKind {
        match p {
            Primitive::Box { .. } => OpKind::Box,
            Primitive::Cylinder { .. } => OpKind::Cylinder,
            Primitive::Sphere { .. } => OpKind::Sphere,
            Primitive::Torus { .. } => OpKind::Torus,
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

/// Why a kernel didn't make a body, in words every kernel's failures map into. The router turns
/// it into the application's error, so the user reads the same kind of message whichever kernel
/// ran.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum BackendError {
    /// The input is wrong whatever the kernel: not finite, out of range, an open profile, an
    /// index past its list.
    #[error("invalid input: {0}")]
    Invalid(String),
    /// This kernel doesn't build this (yet).
    #[error("not supported yet: {0}")]
    Unsupported(String),
    /// Not ported to this kernel: `gap` names the missing piece (for scx, the number and owner in
    /// `docs/scx-gaps.md`), `why` what this operation needed of it. Unlike [`Self::Unsupported`],
    /// it names what is missing.
    #[error("unported ({gap}): {why}")]
    Unported {
        /// The missing piece, as the adapter tags it.
        gap: String,
        /// What the operation needed.
        why: String,
    },
    /// The input's geometry refuses the operation, for the reason the kernel gives in its own
    /// words (a knife edge, faces that fold, a rail that grazes an edge). Unlike
    /// [`Self::Unsupported`] and [`Self::Unported`], nothing is missing from the kernel.
    #[error("refused: {0}")]
    Refused(String),
    /// A size too large for the geometry around it, with the largest size that builds where the
    /// kernel names one.
    #[error("{why}")]
    TooLarge {
        /// What was too large, in words.
        why: String,
        /// The largest size that builds, where the kernel names one.
        largest: Option<f64>,
    },
    /// No room: an inward offset leaves none, walls touch, a wall folds.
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
    /// A body that can't be read from or written to an exchange format.
    #[error("{0}")]
    Exchange(String),
    /// Another error with where it is ([`BackendError::at`]), in the same words.
    #[error("{}", .0.0)]
    Located(Box<(BackendError, location::FailureLocation)>),
}

impl BackendError {
    /// This error with where it is: the point, edge and face of `at`, in the same words; a place
    /// it carries already comes first. A caught panic or a cancel has no place; an empty `at`
    /// changes nothing.
    #[must_use]
    pub fn at(self, at: location::FailureLocation) -> BackendError {
        match self {
            e @ (BackendError::Internal(_) | BackendError::Cancelled(_)) => e,
            e if at.is_empty() => e,
            BackendError::Located(l) => {
                let (e, was) = *l;
                BackendError::Located(Box::new((e, was.or(at))))
            }
            e => BackendError::Located(Box::new((e, at))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_values::Vec3;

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
    }

    #[test]
    fn bool_op_keeps_its_saved_names() {
        assert_eq!(serde_json::to_string(&BoolOp::Cut).ok().as_deref(), Some("\"cut\""));
        assert_eq!(serde_json::from_str::<BoolOp>("\"intersect\"").ok(), Some(BoolOp::Intersect));
    }
}
