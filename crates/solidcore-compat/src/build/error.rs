// Written for solidcorex. Apache-2.0.
//! Why a record did not become geometry or a draft.

use core::fmt;

use scx_brep::{PcurveWriteError, TableFull};
use scx_curve::CurveError;
use scx_num::error::ErrorKind;
use scx_num::frame::FrameError;
use scx_nurbs::NurbsError;
use scx_nurbs_surface::NurbsSurfaceError;
use scx_surface::{ProceduralError, SurfaceError};

use crate::record::{Site, StructureCause, StructureError};

/// A record that did not build: the entity, and why.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BuildError {
    /// The entity, by its position in the record.
    pub site: Site,
    /// Why.
    pub cause: BuildCause,
}

impl BuildError {
    pub(crate) const fn at(site: Site, cause: BuildCause) -> Self {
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

impl From<StructureError> for BuildError {
    fn from(e: StructureError) -> Self {
        Self::at(e.site, BuildCause::Structure(e.cause))
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "body record did not build at {}", self.site.name())
    }
}

impl std::error::Error for BuildError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

/// Why a record did not build.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum BuildCause {
    /// The record is not well formed ([`Brep::validate`](crate::record::Brep::validate)).
    Structure(StructureCause),
    /// A frame's axes are not unit and square. Refused.
    Frame(FrameError),
    /// A frame whose `y` is not `z x x`, `z` being the cross of `x` and `y` the record gives.
    /// Refused.
    NotRightHanded,
    /// A plane whose two axes are parallel or of no length. Refused.
    DegeneratePlane,
    /// A curve the kernel's constructor refuses.
    Curve(CurveError),
    /// A surface the kernel's constructor refuses.
    Surface(SurfaceError),
    /// A spline curve that is not a NURBS curve (knots, weights).
    Nurbs(NurbsError),
    /// A spline surface that is not a NURBS surface (knots, net, weights).
    NurbsSurface(NurbsSurfaceError),
    /// An offset's definition the kernel refuses, or whose net is not within the bound it
    /// states.
    Offset(ProceduralError),
    /// A form that does not lie on its label: a sampled point is this far from it, past the
    /// allowance. Refused.
    FormOffLabel {
        /// The distance, mm.
        distance: f64,
        /// What was allowed, mm.
        allowance: f64,
    },
    /// A circle or ellipse form that does not turn counter-clockwise, at most once round, about
    /// its frame's z axis. Refused.
    FormDirection,
    /// A line form whose ends do not run forward along the line. Refused.
    FormBackward,
    /// A form whose normals are not proved to take one side against its label's over the
    /// face (row `PF2537`): a form folded over its label, or one shorter than the allowance
    /// across and turned from it, whose loops bound no one side of the label. Refused.
    FormSide,
    /// An intersection curve: a traced curve with only its leader. Unsupported (86 Q13).
    IntersectionCurve,
    /// An open (sheet) shell's face used backward that could not be turned over
    /// ([`scx_brep::Draft::turn_over`]): a sheet shell of a solid region, an edge of more than
    /// two fins, or a pcurve that could not follow the turned surface. The kind and stable name
    /// are the turn's own ([`scx_brep::ReverseError`]).
    BackwardSheetFace {
        /// The turn's refusal kind.
        kind: ErrorKind,
        /// The turn's refusal name.
        why: &'static str,
    },
    /// A face two shells use. Unsupported.
    SharedFace,
    /// A vertex loop at a pole of its face's surface that no edge loop of the face passes
    /// through: the kernel's face would need a seam the record does not have (86 IS3).
    /// Unsupported.
    PoleVertexLoop,
    /// A pcurve the exact writer cannot write. See [`PcurveWriteError`].
    Pcurve(PcurveWriteError),
    /// A table ran out of ids.
    TableFull(TableFull),
}

impl BuildCause {
    /// What the caller does next.
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::Structure(c) => c.kind(),
            Self::Frame(e) => e.kind(),
            Self::Curve(e) => e.kind(),
            Self::Surface(e) => e.kind(),
            Self::Nurbs(e) => e.kind(),
            Self::NurbsSurface(e) => e.kind(),
            Self::Offset(e) => e.kind(),
            Self::Pcurve(e) => e.kind(),
            Self::TableFull(e) => e.kind(),
            Self::BackwardSheetFace { kind, .. } => *kind,
            Self::IntersectionCurve | Self::SharedFace | Self::PoleVertexLoop => {
                ErrorKind::Unsupported
            }
            Self::NotRightHanded
            | Self::DegeneratePlane
            | Self::FormOffLabel { .. }
            | Self::FormDirection
            | Self::FormBackward
            | Self::FormSide => ErrorKind::Refused,
        }
    }

    /// The cause's stable name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Structure(c) => c.name(),
            Self::Frame(_) => "frame",
            Self::NotRightHanded => "not_right_handed",
            Self::DegeneratePlane => "degenerate_plane",
            Self::Curve(_) => "curve",
            Self::Surface(_) => "surface",
            Self::Nurbs(_) => "nurbs",
            Self::NurbsSurface(_) => "nurbs_surface",
            Self::Offset(e) => e.name(),
            Self::FormOffLabel { .. } => "form_off_label",
            Self::FormDirection => "form_direction",
            Self::FormBackward => "form_backward",
            Self::FormSide => "form_side",
            Self::IntersectionCurve => "intersection_curve",
            Self::BackwardSheetFace { .. } => "backward_sheet_face",
            Self::SharedFace => "shared_face",
            Self::PoleVertexLoop => "pole_vertex_loop",
            Self::Pcurve(_) => "pcurve",
            Self::TableFull(_) => "table_full",
        }
    }
}

impl fmt::Display for BuildCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Structure(c) => c.fmt(f),
            Self::Frame(e) => write!(f, "frame: {e}"),
            Self::NotRightHanded => f.write_str("a frame's y axis is not z cross x"),
            Self::DegeneratePlane => f.write_str("a plane's axes are parallel or of no length"),
            Self::Curve(e) => write!(f, "curve: {e}"),
            Self::Surface(e) => write!(f, "surface: {e}"),
            Self::Nurbs(e) => write!(f, "spline curve: {e}"),
            Self::NurbsSurface(e) => write!(f, "spline surface: {e}"),
            Self::Offset(e) => write!(f, "offset: {e}"),
            Self::FormOffLabel {
                distance,
                allowance,
            } => write!(
                f,
                "the form is {distance:e} mm from its label, allowed {allowance:e}"
            ),
            Self::FormDirection => {
                f.write_str("a conic's form turns counter-clockwise, at most once round")
            }
            Self::FormBackward => f.write_str("a line's form runs forward along the line"),
            Self::FormSide => {
                f.write_str("a form's normals take one side of its label's over the face")
            }
            Self::IntersectionCurve => {
                f.write_str("an intersection curve has no constructor from its leader")
            }
            Self::BackwardSheetFace { why, .. } => {
                write!(f, "a sheet's face used backward was not turned over: {why}")
            }
            Self::SharedFace => f.write_str("a face used by two shells is not built yet"),
            Self::PoleVertexLoop => {
                f.write_str("a vertex loop at a pole no edge loop passes would need a seam")
            }
            Self::Pcurve(e) => write!(f, "pcurve: {e}"),
            Self::TableFull(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for BuildCause {}

impl scx_brep::Located for BuildCause {
    fn loci(&self) -> Vec<scx_brep::Locus> {
        match self {
            Self::Pcurve(c0) => c0.loci(),
            Self::Structure(..)
            | Self::Frame(..)
            | Self::NotRightHanded
            | Self::DegeneratePlane
            | Self::Curve(..)
            | Self::Surface(..)
            | Self::Nurbs(..)
            | Self::NurbsSurface(..)
            | Self::Offset(..)
            | Self::FormOffLabel { .. }
            | Self::FormDirection
            | Self::FormBackward
            | Self::FormSide
            | Self::IntersectionCurve
            | Self::BackwardSheetFace { .. }
            | Self::SharedFace
            | Self::PoleVertexLoop
            | Self::TableFull(..) => Vec::new(),
        }
    }
}

impl scx_brep::Located for BuildError {
    fn loci(&self) -> Vec<scx_brep::Locus> {
        self.cause.loci()
    }
}
