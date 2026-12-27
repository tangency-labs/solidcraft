//! Topology gaps and gap functions: the cached 3D gap records between topology objects
//! (`SmGap` and its derived classes), lists of them (`SmGapArray`), sampled gaps
//! (`SmGapSample`), and the sampled gap functions from a curve or a surface to a point,
//! a curve or a surface (`SmGapFunction` and its derived classes).
//!
//! Upstream: `source/SMLib/src/SmGap.cpp`, `source/SMLib/inc/SmGap.h`.
//!
//! | Rust                                         | Upstream                                         |
//! |----------------------------------------------|--------------------------------------------------|
//! | [`Gap`]                                      | `SmGap` (the virtual interface over the derived classes) |
//! | [`Gap::length`], [`Gap::is_greater`], [`Gap::is_less`] | `GetLength`, `operator>`, `operator<`    |
//! | [`Gap::assign`]                              | `operator=(const SmGap&)` of every class         |
//! | [`Gap::cache_gap`], [`Gap::gap_end_points`], [`Gap::end_points`], [`GapEndPoints`] | `CacheGap`, `GetGapEndPoints` |
//! | [`Gap::vertex`], [`Gap::vertexuse`], [`Gap::edge`], [`Gap::edgeuse`], [`Gap::face`] | `GetVertex`, `GetVertexuse`, `GetEdge`, `GetEdgeuse`, `GetFace` (base and overrides) |
//! | [`Gap::edge_t`], [`Gap::uv_trim_curve_t`], [`Gap::face_uv`] | `GetEdgeT`, `GetUVTrimCurveT`, `GetFaceUV` (base and overrides) |
//! | [`Gap::type_code`], [`Gap::is_kind_of`], [`types`] | `GetType`, `IsKindOf`, the `Sm*Gap_TYPE` codes |
//! | [`XSECT_TOL_3D`]                             | `SM_XSECT_TOL_3D`                                |
//! | [`VertexEdgeGap`]                            | `SmVertexEdgeGap` (`Set`, `ReSet`, `IsInit`, `GetEdgeT`) |
//! | [`VertexFaceTrimCurveGap`]                   | `SmVertexFaceTrimCurveGap` (`Set`, `ReSet`, `IsInit`, `GetUVTrimCurveT`, `GetFaceUV`) |
//! | [`VertexFaceGap`]                            | `SmVertexFaceGap` (`Set`, `ReSet`, `IsInit`, `GetFaceUV`) |
//! | [`EdgeEdgeGap`]                              | `SmEdgeEdgeGap` (`SetEdgeEdgeGap`, `ReSet`, `IsInit`, `GetEdgeT`) |
//! | [`EdgeFaceTrimCurveGap`]                     | `SmEdgeFaceTrimCurveGap` (`Set`, `GetEdgeT`, `GetUVTrimCurveT`, `GetFaceUV`) |
//! | [`EdgeFaceGap`]                              | `SmEdgeFaceGap` (constructor, `Set`, `SetEdgeuse`, `ReSet`, `IsInit`, `GetEdgeT`, `GetFaceUV`, destructor) |
//! | [`GapArray`]                                 | `SmGapArray` (constructor, `operator[]`, `ReSet`, `GetSize`, `Add`, `Append`, destructor) |
//! | [`GapSample`], [`GapDropType`]               | `SmGapSample` (`GetThisParam`, `GetOtherParam`, `GetLength`, `GetGapDropType`, `SetCanonical`, `SetTolPoint`), `SmGapDropType` |
//! | [`GapFunction`], [`GapSampleType`], [`GapGeometry`] | `SmGapFunction` (constructor, destructor, `SetSampleCnt`, `BuildSampleSet`, `GetMaxGapSample`, `GetMaxIndexSample`, `GetTol`, `GetXSectTol3d`, `GetThis*` / `GetOther*`), `SmGapSampleType` |
//! | [`GapFunction::crv_pt`] ... [`GapFunction::srf_srf`] | the derived class constructors (`SmCrvSrfGapFunction` ...) |
//! | [`GapFunction::evaluate`]                    | `Evaluate` of `SmCrvPtGapFunction`, `SmCrvCrvGapFunction`, `SmCrvSrfGapFunction`, `SmSrfPtGapFunction`, `SmSrfCrvGapFunction`, `SmSrfSrfGapFunction` |
//! | [`add_unique_get_ordered_index`]             | `sm_AddUniqueGetOrderedIndex`                    |
//!
//! Deviations:
//! - The class hierarchy is an enum ([`Gap`]) over plain records; the topology pointers
//!   are ids, so every accessor that follows a pointer takes the [`Brep`]. The setters
//!   (`Set`, `SetEdgeEdgeGap`, the argument constructors) evaluate the gap at once
//!   (`CacheGap`) and so take the B-rep too. `SmGap` used as a bare `double`, the
//!   graphics, dumps, `RefineGeometry` and the base-class `Evaluate` (`SE(SM_ERR)`) have
//!   no counterpart (the enums have no base variant).
//! - Where upstream dereferences null (a vertex edge gap whose vertex use has no edge
//!   use, an edge without curve, a face without surface, an edge parameter without
//!   edge, a UV trim curve parameter without edge use) the port returns
//!   [`SolidError::InvalidInput`]. Statuses upstream ignores (failed evaluations leave
//!   the `SM_UNDEF_DOUBLE` point) are ignored; [`SolidError::Unported`] propagates.
//! - `GetGapEndPoints` reads an existing UV trim curve through `GetOrCreateUVTrimCurve`;
//!   a missing one is created (`topology.edgeuse_p3`), which needs the kernel and the
//!   B-rep mutably: the gap constructors and setters take `k` and `&mut Brep`.
//! - The gap functions borrow their geometry ([`GapGeometry`]); the local
//!   neighbourhoods (`SmCurveClassification`, `BuildLocalNeighborhood`,
//!   `EvaluateNeighborhoodBoundaries`) are not part of this unit and are left out.
//!   `SmBoolean` tri-states are enums / `Option<bool>`.
//! - Sample counts: a count of zero (upstream indexes before the array) and more than
//!   [`MAX_SAMPLES`] samples (upstream allocates whatever the counts say) return
//!   [`SolidError::InvalidInput`] from [`GapFunction::build_sample_set`]. No recursion.
//! - B-spline samples cover the requested interval's knot spans and exact endpoints,
//!   rather than remapping the first spans from the whole knot range (WR-89).
//! - A sample direction no wider than the parameter tolerance contributes its lower
//!   endpoint once. Inverted and non-finite sample intervals are refused.
//! - Interior V samples for non-B-spline surfaces are normalized by
//!   `(jj - cu) / (cv - 1)`, keeping them in `[0.0, 1.0]` (WR-88).
//! - `GapArray::append` maintains the longest-gap index, unlike upstream (WR-90).
//! - A drop onto a procedural blend that its net does not answer (the B-rep check's
//!   edge/face gaps, [`GapFunction::evaluate`]) is searched on the blend's net, then solved
//!   locally on the definition from the net's foot ([`blend_drop`]): the drop's answer is
//!   the definition's closest point, and the net only finds where to start it.

use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::p2::BSPLINE_CURVE_TYPE;
use crate::curve::curve::p6::DroppedPoint;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignored, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::{are_same_to_tol, eff_zero_param};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQ, UNDEF_DOUBLE};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::nurbs::math::NOZ;
use crate::surface::procedural_blend::NetScope;
use crate::surface::surface::p2::B_SPLINE_SURFACE_TYPE;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p7::{drop_result_verdict, DropVerdict};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::vertexuse as vu1;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, VertexId, VertexuseId};

const OP: &str = "heal::gap";
const OP_GF: &str = "heal::gap::GapFunction";

use crate::error::heal::HealFailure;

/// `SM_XSECT_TOL_3D` (`2 * SM_ZONE_TOL_3D`): the default gap tolerance.
pub const XSECT_TOL_3D: f64 = 2.0 * 1.0e-5;

/// Largest number of samples a gap function builds (`SampleCntU * SampleCntV` after
/// the B-spline adjustment); more is [`SolidError::InvalidInput`].
pub const MAX_SAMPLES: usize = 1 << 22;

/// `SmTopoTypes.h` type codes of the gap classes.
pub mod types {
    /// `SmGap_TYPE`.
    pub const GAP: i64 = 16640;
    /// `SmVertexEdgeGap_TYPE`.
    pub const VERTEX_EDGE_GAP: i64 = 16642;
    /// `SmVertexFaceTrimCurveGap_TYPE`.
    pub const VERTEX_FACE_TRIM_CURVE_GAP: i64 = 16644;
    /// `SmVertexFaceGap_TYPE`.
    pub const VERTEX_FACE_GAP: i64 = 16646;
    /// `SmEdgeEdgeGap_TYPE`.
    pub const EDGE_EDGE_GAP: i64 = 16647;
    /// `SmEdgeFaceTrimCurveGap_TYPE`.
    pub const EDGE_FACE_TRIM_CURVE_GAP: i64 = 16648;
    /// `SmEdgeFaceGap_TYPE`.
    pub const EDGE_FACE_GAP: i64 = 16650;
}

fn null(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// A point whose evaluation status upstream ignores: `SM_UNDEF_DOUBLE` on failure.
fn point_or_undef(r: Result<Point3>) -> Result<Point3> {
    Ok(ignored(r)?.unwrap_or(Vec3::UNDEF))
}

// ---- gap records ----------------------------------------------------------------------

/// A gap between a vertex and the end of an edge's curve it bounds
/// (`SmVertexEdgeGap`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertexEdgeGap {
    /// `m_dGap3d`: the gap (`-SM_UNDEF_DOUBLE` when undefined).
    pub gap_3d: f64,
    /// `m_pVertexuse`: the vertex use connecting the vertex to the edge.
    pub vertexuse: Option<VertexuseId>,
    /// `m_dEdgeT`: the edge curve parameter bounding the gap.
    pub edge_t: f64,
}

impl Default for VertexEdgeGap {
    fn default() -> Self {
        Self::new()
    }
}

impl VertexEdgeGap {
    /// `SmVertexEdgeGap()`: the reset state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            gap_3d: -UNDEF_DOUBLE,
            vertexuse: None,
            edge_t: UNDEF_DOUBLE,
        }
    }

    /// `SmVertexEdgeGap(pVertexuse, dEdgeT)`: [`VertexEdgeGap::set`] on a new record.
    ///
    /// # Errors
    ///
    /// As [`VertexEdgeGap::set`].
    pub fn with(
        k: &Kernel,
        b: &mut Brep,
        vertexuse: Option<VertexuseId>,
        edge_t: f64,
    ) -> Result<Self> {
        let mut g = Self::new();
        g.set(k, b, vertexuse, edge_t)?;
        Ok(g)
    }

    /// `IsInit`: a vertex use is set.
    #[must_use]
    pub const fn is_init(&self) -> bool {
        self.vertexuse.is_some()
    }

    /// `ReSet`: back to the uninitialised state.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// `Set`: records the vertex use and parameter and evaluates the gap
    /// (`CacheGap`) unless the parameter is `SM_UNDEF_DOUBLE`.
    ///
    /// # Errors
    ///
    /// Those of [`Gap::cache_gap`].
    pub fn set(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        vertexuse: Option<VertexuseId>,
        edge_t: f64,
    ) -> Result<()> {
        self.vertexuse = vertexuse;
        self.edge_t = edge_t;
        // (upstream: if(m_dEdgeT != SM_UNDEF_DOUBLE) CacheGap() else undefined)
        if self.edge_t == UNDEF_DOUBLE {
            self.gap_3d = -UNDEF_DOUBLE;
        } else {
            self.gap_3d = Gap::from(*self).end_point_distance(k, b)?;
        }
        Ok(())
    }
}

/// A gap between a vertex and the face's surface point of the UV trim curve end it
/// bounds (`SmVertexFaceTrimCurveGap`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertexFaceTrimCurveGap {
    /// `m_dGap3d`: the gap (`-SM_UNDEF_DOUBLE` when undefined).
    pub gap_3d: f64,
    /// `m_pVertexuse`: the vertex use connecting the vertex to the face through an
    /// edge.
    pub vertexuse: Option<VertexuseId>,
    /// `m_dUVTrimCurveT`: the UV trim curve parameter bounding the gap.
    pub uv_trim_curve_t: f64,
}

impl Default for VertexFaceTrimCurveGap {
    fn default() -> Self {
        Self::new()
    }
}

impl VertexFaceTrimCurveGap {
    /// `SmVertexFaceTrimCurveGap()`: the reset state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            gap_3d: -UNDEF_DOUBLE,
            vertexuse: None,
            uv_trim_curve_t: UNDEF_DOUBLE,
        }
    }

    /// `SmVertexFaceTrimCurveGap(pVertexuse, dUVTrimCurveT)`.
    ///
    /// # Errors
    ///
    /// As [`VertexFaceTrimCurveGap::set`].
    pub fn with(
        k: &Kernel,
        b: &mut Brep,
        vertexuse: Option<VertexuseId>,
        uv_trim_curve_t: f64,
    ) -> Result<Self> {
        let mut g = Self::new();
        g.set(k, b, vertexuse, uv_trim_curve_t)?;
        Ok(g)
    }

    /// `IsInit`: a vertex use is set.
    #[must_use]
    pub const fn is_init(&self) -> bool {
        self.vertexuse.is_some()
    }

    /// `ReSet`: back to the uninitialised state.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// `Set`: records the vertex use and parameter and evaluates the gap when both are
    /// set.
    ///
    /// # Errors
    ///
    /// Those of [`Gap::cache_gap`].
    pub fn set(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        vertexuse: Option<VertexuseId>,
        uv_trim_curve_t: f64,
    ) -> Result<()> {
        self.vertexuse = vertexuse;
        self.uv_trim_curve_t = uv_trim_curve_t;
        if self.vertexuse.is_some() && self.uv_trim_curve_t != UNDEF_DOUBLE {
            self.gap_3d = Gap::from(*self).end_point_distance(k, b)?;
        } else {
            self.gap_3d = -UNDEF_DOUBLE;
        }
        Ok(())
    }
}

/// A gap between a vertex and the surface of a face it bounds (`SmVertexFaceGap`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertexFaceGap {
    /// `m_dGap3d`: the gap (`-SM_UNDEF_DOUBLE` when undefined).
    pub gap_3d: f64,
    /// `m_pVertexuse`: the vertex use connecting the vertex to the face.
    pub vertexuse: Option<VertexuseId>,
    /// `m_sFaceUV`: the surface parameter bounding the gap.
    pub face_uv: Point2,
}

impl Default for VertexFaceGap {
    fn default() -> Self {
        Self::new()
    }
}

impl VertexFaceGap {
    /// `SmVertexFaceGap()`: the reset state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            gap_3d: -UNDEF_DOUBLE,
            vertexuse: None,
            face_uv: Point2::UNDEF,
        }
    }

    /// `SmVertexFaceGap(pVertexuse, pFaceUV)`.
    ///
    /// # Errors
    ///
    /// As [`VertexFaceGap::set`].
    pub fn with(
        k: &Kernel,
        b: &mut Brep,
        vertexuse: Option<VertexuseId>,
        face_uv: Option<Point2>,
    ) -> Result<Self> {
        let mut g = Self::new();
        g.set(k, b, vertexuse, face_uv)?;
        Ok(g)
    }

    /// `IsInit`: a vertex use is set.
    #[must_use]
    pub const fn is_init(&self) -> bool {
        self.vertexuse.is_some()
    }

    /// `ReSet`: back to the uninitialised state.
    pub fn reset(&mut self) {
        self.gap_3d = -UNDEF_DOUBLE;
        self.vertexuse = None;
        self.face_uv.set_uninitialized();
    }

    /// `Set`: records the vertex use and, when it and an initialised `face_uv` are
    /// given, the surface parameter and the gap; else the parameter and gap are reset.
    ///
    /// # Errors
    ///
    /// Those of [`Gap::cache_gap`].
    pub fn set(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        vertexuse: Option<VertexuseId>,
        face_uv: Option<Point2>,
    ) -> Result<()> {
        self.vertexuse = vertexuse;
        match face_uv {
            Some(uv) if vertexuse.is_some() && uv.is_initialized() => {
                self.face_uv = uv;
                self.gap_3d = Gap::from(*self).end_point_distance(k, b)?;
            }
            _ => {
                self.face_uv.set_uninitialized();
                self.gap_3d = -UNDEF_DOUBLE;
            }
        }
        Ok(())
    }
}

/// A gap between an edge use's end and the next edge use's start
/// (`SmEdgeEdgeGap`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeEdgeGap {
    /// `m_dGap3d`: the gap (`-SM_UNDEF_DOUBLE` when undefined).
    pub gap_3d: f64,
    /// `m_pEdgeuse0`.
    pub edgeuse0: Option<EdgeuseId>,
    /// `m_pEdgeuse1`.
    pub edgeuse1: Option<EdgeuseId>,
    /// `m_dEdgeT0`: the first edge's curve parameter bounding the gap.
    pub edge_t0: f64,
    /// `m_dEdgeT1`: the second edge's curve parameter bounding the gap.
    pub edge_t1: f64,
}

impl Default for EdgeEdgeGap {
    fn default() -> Self {
        Self::new()
    }
}

impl EdgeEdgeGap {
    /// `SmEdgeEdgeGap()`: the reset state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            gap_3d: -UNDEF_DOUBLE,
            edgeuse0: None,
            edgeuse1: None,
            edge_t0: UNDEF_DOUBLE,
            edge_t1: UNDEF_DOUBLE,
        }
    }

    /// `SmEdgeEdgeGap(pEdgeuse0, pEdgeuse1, dEdgeT0, dEdgeT1)`.
    ///
    /// # Errors
    ///
    /// As [`EdgeEdgeGap::set_edge_edge_gap`].
    pub fn with(
        k: &Kernel,
        b: &mut Brep,
        edgeuse0: Option<EdgeuseId>,
        edgeuse1: Option<EdgeuseId>,
        edge_t0: f64,
        edge_t1: f64,
    ) -> Result<Self> {
        let mut g = Self::new();
        g.set_edge_edge_gap(k, b, edgeuse0, edgeuse1, edge_t0, edge_t1)?;
        Ok(g)
    }

    /// `IsInit`: both edge uses are set.
    #[must_use]
    pub const fn is_init(&self) -> bool {
        self.edgeuse0.is_some() && self.edgeuse1.is_some()
    }

    /// `ReSet`: back to the uninitialised state.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// `SetEdgeuse(pEdgeuse, lIndx)`: names edge use `0` or (any other index) `1`.
    pub fn set_edgeuse(&mut self, edgeuse: Option<EdgeuseId>, index: usize) {
        if index == 0 {
            self.edgeuse0 = edgeuse;
        } else {
            self.edgeuse1 = edgeuse;
        }
    }

    /// `SetEdgeEdgeGap`: records both edge uses and parameters and evaluates the gap
    /// unless a parameter is `SM_UNDEF_DOUBLE`.
    ///
    /// # Errors
    ///
    /// Those of [`Gap::cache_gap`].
    pub fn set_edge_edge_gap(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        edgeuse0: Option<EdgeuseId>,
        edgeuse1: Option<EdgeuseId>,
        edge_t0: f64,
        edge_t1: f64,
    ) -> Result<()> {
        self.edgeuse0 = edgeuse0;
        self.edgeuse1 = edgeuse1;
        self.edge_t0 = edge_t0;
        self.edge_t1 = edge_t1;
        if self.edge_t0 != UNDEF_DOUBLE && self.edge_t1 != UNDEF_DOUBLE {
            self.gap_3d = Gap::from(*self).end_point_distance(k, b)?;
        } else {
            self.gap_3d = -UNDEF_DOUBLE;
        }
        Ok(())
    }
}

/// A gap between an edge's curve and the face's surface image of its UV trim curve
/// (`SmEdgeFaceTrimCurveGap`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeFaceTrimCurveGap {
    /// `m_dGap3d`: the gap (`-SM_UNDEF_DOUBLE` when undefined).
    pub gap_3d: f64,
    /// `m_pEdgeuse`: the edge use connecting the edge to the face.
    pub edgeuse: Option<EdgeuseId>,
    /// `m_dEdgeT`: the edge curve parameter bounding the gap.
    pub edge_t: f64,
    /// `m_dUVTrimCurveT`: the UV trim curve parameter bounding the gap.
    pub uv_trim_curve_t: f64,
}

impl Default for EdgeFaceTrimCurveGap {
    fn default() -> Self {
        Self::new()
    }
}

impl EdgeFaceTrimCurveGap {
    /// `SmEdgeFaceTrimCurveGap()`: the reset state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            gap_3d: -UNDEF_DOUBLE,
            edgeuse: None,
            edge_t: UNDEF_DOUBLE,
            uv_trim_curve_t: UNDEF_DOUBLE,
        }
    }

    /// `SmEdgeFaceTrimCurveGap(pEdgeuse, dEdgeT, dUVTrimCurveT)`.
    ///
    /// # Errors
    ///
    /// As [`EdgeFaceTrimCurveGap::set`].
    pub fn with(
        k: &Kernel,
        b: &mut Brep,
        edgeuse: Option<EdgeuseId>,
        edge_t: f64,
        uv_trim_curve_t: f64,
    ) -> Result<Self> {
        let mut g = Self::new();
        g.set(k, b, edgeuse, edge_t, uv_trim_curve_t)?;
        Ok(g)
    }

    /// `IsInit`: an edge use is set.
    #[must_use]
    pub const fn is_init(&self) -> bool {
        self.edgeuse.is_some()
    }

    /// `ReSet`: back to the uninitialised state.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// `Set`: records the edge use and parameters and evaluates the gap when all are
    /// set.
    ///
    /// # Errors
    ///
    /// Those of [`Gap::cache_gap`].
    pub fn set(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        edgeuse: Option<EdgeuseId>,
        edge_t: f64,
        uv_trim_curve_t: f64,
    ) -> Result<()> {
        self.edgeuse = edgeuse;
        self.edge_t = edge_t;
        self.uv_trim_curve_t = uv_trim_curve_t;
        if self.edgeuse.is_some()
            && self.edge_t != UNDEF_DOUBLE
            && self.uv_trim_curve_t != UNDEF_DOUBLE
        {
            self.gap_3d = Gap::from(*self).end_point_distance(k, b)?;
        } else {
            self.gap_3d = -UNDEF_DOUBLE;
        }
        Ok(())
    }
}

/// A gap between an edge's curve and its face's surface (`SmEdgeFaceGap`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeFaceGap {
    /// `m_dGap3d`: the gap (`-SM_UNDEF_DOUBLE` when undefined).
    pub gap_3d: f64,
    /// `m_pEdgeuse`: the edge use connecting the edge to the face (`None`: not set).
    pub edgeuse: Option<EdgeuseId>,
    /// `m_dEdgeT`: the edge curve parameter bounding the gap.
    pub edge_t: f64,
    /// `m_sFaceUV`: the surface parameter bounding the gap.
    pub face_uv: Point2,
}

impl Default for EdgeFaceGap {
    fn default() -> Self {
        Self::new()
    }
}

impl EdgeFaceGap {
    /// `SmEdgeFaceGap()`: the reset state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            gap_3d: -UNDEF_DOUBLE,
            edgeuse: None,
            edge_t: UNDEF_DOUBLE,
            face_uv: Point2::UNDEF,
        }
    }

    /// `SmEdgeFaceGap(pEdgeuse, dEdgeT, pFaceUV)`.
    ///
    /// # Errors
    ///
    /// As [`EdgeFaceGap::set`].
    pub fn with(
        k: &Kernel,
        b: &mut Brep,
        edgeuse: Option<EdgeuseId>,
        edge_t: f64,
        face_uv: Option<Point2>,
    ) -> Result<Self> {
        let mut g = Self::new();
        g.set(k, b, edgeuse, edge_t, face_uv)?;
        Ok(g)
    }

    /// `IsInit`: an edge use is set.
    #[must_use]
    pub const fn is_init(&self) -> bool {
        self.edgeuse.is_some()
    }

    /// `ReSet`: back to the uninitialised state.
    pub fn reset(&mut self) {
        self.gap_3d = -UNDEF_DOUBLE;
        self.edgeuse = None;
        self.edge_t = UNDEF_DOUBLE;
        self.face_uv.set_uninitialized();
    }

    /// `SetEdgeuse`: names a different edge use (a mate sharing the gap).
    pub fn set_edgeuse(&mut self, edgeuse: Option<EdgeuseId>) {
        self.edgeuse = edgeuse;
    }

    /// `Set`: records the edge use and parameter and, when both and an initialised
    /// `face_uv` are given, the surface parameter and the gap; else the surface
    /// parameter and gap are reset.
    ///
    /// # Errors
    ///
    /// Those of [`Gap::cache_gap`].
    pub fn set(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        edgeuse: Option<EdgeuseId>,
        edge_t: f64,
        face_uv: Option<Point2>,
    ) -> Result<()> {
        self.edgeuse = edgeuse;
        self.edge_t = edge_t;
        match face_uv {
            Some(uv) if edgeuse.is_some() && edge_t != UNDEF_DOUBLE && uv.is_initialized() => {
                self.face_uv = uv;
                self.gap_3d = Gap::from(*self).end_point_distance(k, b)?;
            }
            _ => {
                self.face_uv.set_uninitialized();
                self.gap_3d = -UNDEF_DOUBLE;
            }
        }
        Ok(())
    }
}

/// Any gap record (`SmGap*`): the virtual interface of the gap classes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gap {
    /// `SmVertexEdgeGap`.
    VertexEdge(VertexEdgeGap),
    /// `SmVertexFaceTrimCurveGap`.
    VertexFaceTrimCurve(VertexFaceTrimCurveGap),
    /// `SmVertexFaceGap`.
    VertexFace(VertexFaceGap),
    /// `SmEdgeEdgeGap`.
    EdgeEdge(EdgeEdgeGap),
    /// `SmEdgeFaceTrimCurveGap`.
    EdgeFaceTrimCurve(EdgeFaceTrimCurveGap),
    /// `SmEdgeFaceGap`.
    EdgeFace(EdgeFaceGap),
}

impl From<VertexEdgeGap> for Gap {
    fn from(g: VertexEdgeGap) -> Self {
        Self::VertexEdge(g)
    }
}

impl From<VertexFaceTrimCurveGap> for Gap {
    fn from(g: VertexFaceTrimCurveGap) -> Self {
        Self::VertexFaceTrimCurve(g)
    }
}

impl From<VertexFaceGap> for Gap {
    fn from(g: VertexFaceGap) -> Self {
        Self::VertexFace(g)
    }
}

impl From<EdgeEdgeGap> for Gap {
    fn from(g: EdgeEdgeGap) -> Self {
        Self::EdgeEdge(g)
    }
}

impl From<EdgeFaceTrimCurveGap> for Gap {
    fn from(g: EdgeFaceTrimCurveGap) -> Self {
        Self::EdgeFaceTrimCurve(g)
    }
}

impl From<EdgeFaceGap> for Gap {
    fn from(g: EdgeFaceGap) -> Self {
        Self::EdgeFace(g)
    }
}

/// The edge of a vertex use's edge use (`m_pVertexuse->GetEdgeuse()->GetEdge()`; the
/// edge use is dereferenced).
fn vertexuse_edge(b: &Brep, vu: VertexuseId) -> Result<Option<EdgeId>> {
    let eu = vu1::edgeuse(b, vu)?.ok_or_else(|| null("GetEdge: vertex use without edge use"))?;
    eu1::edge(b, eu)
}

/// `m_pVertexuse->GetFaceuse() ? ->GetFace() : NULL`.
fn vertexuse_face(b: &Brep, vu: Option<VertexuseId>) -> Result<Option<FaceId>> {
    let Some(vu) = vu else {
        return Ok(None);
    };
    match vu1::faceuse(b, vu)? {
        Some(fu) => eu1::faceuse_face(b, fu),
        None => Ok(None),
    }
}

/// `pEdgeuse->GetUVTrimCurve()->EvaluatePoint(t)` as a UV point, `[SM_UNDEF_DOUBLE,
/// SM_UNDEF_DOUBLE]` without edge use or curve.
fn trim_curve_uv(k: &Kernel, b: &Brep, eu: Option<EdgeuseId>, t: f64) -> Result<Point2> {
    let Some(eu) = eu else {
        return Ok(Point2::UNDEF);
    };
    match eu1::uv_trim_curve(b, eu)?.0 {
        Some(c) => {
            let p = point_or_undef(c.evaluate_point(k, t))?;
            Ok(Point2::new(p.x, p.y))
        }
        None => Ok(Point2::UNDEF),
    }
}

/// The end points `GetGapEndPoints` found: the first two it set (`SM_UNDEF_DOUBLE`
/// where it set none) and how many it found (upstream fails unless two).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GapEndPoints {
    /// `rPoint1`.
    pub point1: Point3,
    /// `rPoint2`.
    pub point2: Point3,
    /// The number of end points found (`lCnt`).
    pub count: usize,
}

impl Gap {
    /// `GetLength` (`m_dGap3d`).
    #[must_use]
    pub const fn length(&self) -> f64 {
        match self {
            Self::VertexEdge(g) => g.gap_3d,
            Self::VertexFaceTrimCurve(g) => g.gap_3d,
            Self::VertexFace(g) => g.gap_3d,
            Self::EdgeEdge(g) => g.gap_3d,
            Self::EdgeFaceTrimCurve(g) => g.gap_3d,
            Self::EdgeFace(g) => g.gap_3d,
        }
    }

    fn length_mut(&mut self) -> &mut f64 {
        match self {
            Self::VertexEdge(g) => &mut g.gap_3d,
            Self::VertexFaceTrimCurve(g) => &mut g.gap_3d,
            Self::VertexFace(g) => &mut g.gap_3d,
            Self::EdgeEdge(g) => &mut g.gap_3d,
            Self::EdgeFaceTrimCurve(g) => &mut g.gap_3d,
            Self::EdgeFace(g) => &mut g.gap_3d,
        }
    }

    /// `operator>`: this gap is longer.
    #[must_use]
    pub fn is_greater(&self, other: &Self) -> bool {
        self.length() > other.length()
    }

    /// `operator<`: this gap is shorter.
    #[must_use]
    pub fn is_less(&self, other: &Self) -> bool {
        self.length() < other.length()
    }

    /// `operator=(const SmGap&)`: copies the gap length, and the topology and
    /// parameters when `other` is of the same class.
    pub fn assign(&mut self, other: &Self) {
        *self.length_mut() = other.length();
        match (self, other) {
            (Self::VertexEdge(a), Self::VertexEdge(o)) => {
                a.vertexuse = o.vertexuse;
                a.edge_t = o.edge_t;
            }
            (Self::VertexFaceTrimCurve(a), Self::VertexFaceTrimCurve(o)) => {
                a.vertexuse = o.vertexuse;
                a.uv_trim_curve_t = o.uv_trim_curve_t;
            }
            (Self::VertexFace(a), Self::VertexFace(o)) => {
                a.vertexuse = o.vertexuse;
                a.face_uv = o.face_uv;
            }
            (Self::EdgeEdge(a), Self::EdgeEdge(o)) => {
                a.edgeuse0 = o.edgeuse0;
                a.edgeuse1 = o.edgeuse1;
                a.edge_t0 = o.edge_t0;
                a.edge_t1 = o.edge_t1;
            }
            (Self::EdgeFaceTrimCurve(a), Self::EdgeFaceTrimCurve(o)) => {
                a.edgeuse = o.edgeuse;
                a.edge_t = o.edge_t;
                a.uv_trim_curve_t = o.uv_trim_curve_t;
            }
            (Self::EdgeFace(a), Self::EdgeFace(o)) => {
                a.edgeuse = o.edgeuse;
                a.edge_t = o.edge_t;
                a.face_uv = o.face_uv;
            }
            _ => {}
        }
    }

    /// `IsInit`.
    #[must_use]
    pub const fn is_init(&self) -> bool {
        match self {
            Self::VertexEdge(g) => g.is_init(),
            Self::VertexFaceTrimCurve(g) => g.is_init(),
            Self::VertexFace(g) => g.is_init(),
            Self::EdgeEdge(g) => g.is_init(),
            Self::EdgeFaceTrimCurve(g) => g.is_init(),
            Self::EdgeFace(g) => g.is_init(),
        }
    }

    /// `GetType`: the class's `SmTopoTypes.h` code ([`types`]).
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        match self {
            Self::VertexEdge(_) => types::VERTEX_EDGE_GAP,
            Self::VertexFaceTrimCurve(_) => types::VERTEX_FACE_TRIM_CURVE_GAP,
            Self::VertexFace(_) => types::VERTEX_FACE_GAP,
            Self::EdgeEdge(_) => types::EDGE_EDGE_GAP,
            Self::EdgeFaceTrimCurve(_) => types::EDGE_FACE_TRIM_CURVE_GAP,
            Self::EdgeFace(_) => types::EDGE_FACE_GAP,
        }
    }

    /// `IsKindOf`: the class's own code or `SmGap_TYPE`.
    #[must_use]
    pub const fn is_kind_of(&self, t: i64) -> bool {
        t == self.type_code() || t == types::GAP
    }

    /// `GetVertexuse`: the vertex use of a vertex gap.
    #[must_use]
    pub const fn vertexuse(&self) -> Option<VertexuseId> {
        match self {
            Self::VertexEdge(g) => g.vertexuse,
            Self::VertexFaceTrimCurve(g) => g.vertexuse,
            Self::VertexFace(g) => g.vertexuse,
            Self::EdgeEdge(_) | Self::EdgeFaceTrimCurve(_) | Self::EdgeFace(_) => None,
        }
    }

    /// `GetVertex`: the vertex of a vertex gap's vertex use.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling id.
    pub fn vertex(&self, b: &Brep) -> Result<Option<VertexId>> {
        match self.vertexuse() {
            Some(vu) => vu1::vertex(b, vu),
            None => Ok(None),
        }
    }

    /// `GetEdgeuse(lIndx)`: the edge use bounding the gap (index `0`; an edge/edge gap
    /// also index `1`).
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling id.
    pub fn edgeuse(&self, b: &Brep, index: usize) -> Result<Option<EdgeuseId>> {
        Ok(match self {
            Self::VertexEdge(VertexEdgeGap { vertexuse, .. })
            | Self::VertexFaceTrimCurve(VertexFaceTrimCurveGap { vertexuse, .. }) => {
                match (index, vertexuse) {
                    (0, Some(vu)) => vu1::edgeuse(b, *vu)?,
                    _ => None,
                }
            }
            Self::VertexFace(_) => None,
            Self::EdgeEdge(g) => match index {
                0 => g.edgeuse0,
                1 => g.edgeuse1,
                _ => None,
            },
            Self::EdgeFaceTrimCurve(g) => {
                if index == 0 {
                    g.edgeuse
                } else {
                    None
                }
            }
            Self::EdgeFace(g) => {
                if index == 0 {
                    g.edgeuse
                } else {
                    None
                }
            }
        })
    }

    /// `GetEdge(lIndx)`: the edge bounding the gap.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for a
    /// vertex/edge gap whose vertex use has no edge use (upstream dereferences it).
    pub fn edge(&self, b: &Brep, index: usize) -> Result<Option<EdgeId>> {
        match self {
            Self::VertexEdge(g) => match (index, g.vertexuse) {
                (0, Some(vu)) => vertexuse_edge(b, vu),
                _ => Ok(None),
            },
            // (not overridden: the base class NULL)
            Self::VertexFaceTrimCurve(_) | Self::VertexFace(_) => Ok(None),
            Self::EdgeEdge(g) => {
                let eu = match index {
                    0 => g.edgeuse0,
                    1 => g.edgeuse1,
                    _ => None,
                };
                match eu {
                    Some(eu) => eu1::edge(b, eu),
                    None => Ok(None),
                }
            }
            Self::EdgeFaceTrimCurve(EdgeFaceTrimCurveGap { edgeuse, .. })
            | Self::EdgeFace(EdgeFaceGap { edgeuse, .. }) => match (index, edgeuse) {
                (0, Some(eu)) => eu1::edge(b, *eu),
                _ => Ok(None),
            },
        }
    }

    /// `GetFace`: the face bounding the gap.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] where
    /// upstream dereferences null (`GetFaceuse` / `GetFace` of the use).
    pub fn face(&self, b: &Brep) -> Result<Option<FaceId>> {
        match self {
            Self::VertexEdge(_) | Self::EdgeEdge(_) => Ok(None),
            Self::VertexFaceTrimCurve(VertexFaceTrimCurveGap { vertexuse, .. })
            | Self::VertexFace(VertexFaceGap { vertexuse, .. }) => vertexuse_face(b, *vertexuse),
            Self::EdgeFaceTrimCurve(EdgeFaceTrimCurveGap { edgeuse, .. })
            | Self::EdgeFace(EdgeFaceGap { edgeuse, .. }) => match edgeuse {
                Some(eu) => eu1::face(b, *eu),
                None => Ok(None),
            },
        }
    }

    /// `GetEdgeT(lIndx)`: the edge curve parameter bounding the gap,
    /// `SM_UNDEF_DOUBLE` when not bounded by an edge.
    #[must_use]
    pub const fn edge_t(&self, index: usize) -> f64 {
        match self {
            Self::VertexEdge(VertexEdgeGap { edge_t, .. })
            | Self::EdgeFaceTrimCurve(EdgeFaceTrimCurveGap { edge_t, .. })
            | Self::EdgeFace(EdgeFaceGap { edge_t, .. }) => {
                if index == 0 {
                    *edge_t
                } else {
                    UNDEF_DOUBLE
                }
            }
            Self::EdgeEdge(g) => {
                if index == 0 {
                    g.edge_t0
                } else {
                    g.edge_t1
                }
            }
            Self::VertexFaceTrimCurve(_) | Self::VertexFace(_) => UNDEF_DOUBLE,
        }
    }

    /// `GetUVTrimCurveT`: the UV trim curve parameter bounding the gap,
    /// `SM_UNDEF_DOUBLE` when not bounded by a face trim curve.
    #[must_use]
    pub const fn uv_trim_curve_t(&self) -> f64 {
        match self {
            Self::VertexFaceTrimCurve(g) => g.uv_trim_curve_t,
            Self::EdgeFaceTrimCurve(g) => g.uv_trim_curve_t,
            _ => UNDEF_DOUBLE,
        }
    }

    /// `GetFaceUV`: the surface parameter bounding the gap (for a trim curve gap the
    /// UV trim curve's point), `[SM_UNDEF_DOUBLE, SM_UNDEF_DOUBLE]` when not bounded by
    /// a face.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling id; [`SolidError::Unported`] from the
    /// trim curve evaluation.
    pub fn face_uv(&self, k: &Kernel, b: &Brep) -> Result<Point2> {
        match self {
            Self::VertexFace(g) => Ok(g.face_uv),
            Self::EdgeFace(g) => Ok(g.face_uv),
            Self::VertexFaceTrimCurve(g) => {
                let eu = match g.vertexuse {
                    Some(vu) => vu1::edgeuse(b, vu)?,
                    None => None,
                };
                trim_curve_uv(k, b, eu, g.uv_trim_curve_t)
            }
            Self::EdgeFaceTrimCurve(g) => trim_curve_uv(k, b, g.edgeuse, g.uv_trim_curve_t),
            Self::VertexEdge(_) | Self::EdgeEdge(_) => Ok(Point2::UNDEF),
        }
    }

    /// `GetGapEndPoints` without the final count check: the points as upstream leaves
    /// them and their count.
    ///
    /// UV trim curves are created when missing, then evaluated in place on their
    /// edge use or mate. Copy construction can normalize close knots and change the
    /// stored curve's parameterization, so endpoint evaluation must not copy it.
    ///
    /// # Errors
    ///
    /// As [`Gap::gap_end_points`] but `SM_ERR`.
    pub fn end_points(&self, k: &Kernel, b: &mut Brep) -> Result<GapEndPoints> {
        // rather than a bunch of derived methods - build the logic here to get end points
        let vertex = self.vertex(b)?;
        let edge0 = self.edge(b, 0)?;
        let edgeuse0 = self.edgeuse(b, 0)?;
        let edge1 = self.edge(b, 1)?;
        let face = self.face(b)?;

        let edge_t0 = self.edge_t(0);
        let edge_t1 = self.edge_t(1);
        let uv_trim_curve_t = self.uv_trim_curve_t();
        let face_uv = self.face_uv(k, b)?;

        // locals
        let mut out = GapEndPoints {
            point1: Vec3::UNDEF,
            point2: Vec3::UNDEF,
            count: 0,
        };
        // (upstream's pTarget: the first point until one is set, then the second)
        let mut second = false;
        let put = |o: &mut GapEndPoints, second: bool, p: Point3| {
            if second {
                o.point2 = p;
            } else {
                o.point1 = p;
            }
        };

        // Point = Vertex->Point
        if let Some(v) = vertex {
            put(&mut out, second, b.vertex(v)?.point);
            second = true;
            out.count += 1;
        }

        // Point = Edge0->Curve(T0)
        if edge_t0 != UNDEF_DOUBLE {
            let e =
                edge0.ok_or_else(|| null("GetGapEndPoints: an EdgeT0 value without an Edge0"))?;
            let c = b
                .edge(e)?
                .curve
                .as_ref()
                .ok_or_else(|| null("GetGapEndPoints: edge without curve"))?;
            if let Some(p) = ignored(c.evaluate_point(k, edge_t0))? {
                put(&mut out, second, p);
            }
            second = true;
            out.count += 1;
        }

        // Point = Edge1->Curve(T1)
        if edge_t1 != UNDEF_DOUBLE {
            let e =
                edge1.ok_or_else(|| null("GetGapEndPoints: an EdgeT1 value without an Edge1"))?;
            let c = b
                .edge(e)?
                .curve
                .as_ref()
                .ok_or_else(|| null("GetGapEndPoints: edge without curve"))?;
            if let Some(p) = ignored(c.evaluate_point(k, edge_t1))? {
                put(&mut out, second, p);
            }
            second = true;
            out.count += 1;
        }

        // Point = Face->Surface->Evaluate(UVTrimCurve(T))
        if uv_trim_curve_t != UNDEF_DOUBLE {
            let eu = edgeuse0
                .ok_or_else(|| null("GetGapEndPoints: a UVTrimCurve without an Edgeuse"))?;
            // GetOrCreate's ordinary status is ignored upstream. Finish its mutable
            // work before borrowing the stored curve and surface for evaluation.
            let _ = crate::topology::edgeuse::p3::get_or_create_uv_trim_curve(
                k, b, eu, false, false, true,
            )?;
            let uv_curve = eu1::uv_trim_curve(b, eu)?.0;
            let surface = match face {
                Some(f) => b.face(f)?.surface.as_ref(),
                None => None,
            };
            // (a missing curve leaves `sPtUV` at its constructed `SM_UNDEF_DOUBLE`s)
            let pt_uv = match uv_curve {
                Some(c) => point_or_undef(c.evaluate_point(k, uv_trim_curve_t))?,
                None => Vec3::UNDEF,
            };
            if let Some(s) = surface {
                if let Some(p) = ignored(s.evaluate_point(k, Point2::new(pt_uv.x, pt_uv.y)))? {
                    put(&mut out, second, p);
                }
                // (upstream then moves pTarget to the second point; nothing follows)
            }
            out.count += 1;
        }
        // Point = Face->Surface(U,V)
        // note: the following else is needed: the trim curve gaps return both
        //       dUVTrimCurveT and sFaceUV values - only evaluate one
        else if face_uv.is_initialized() {
            let f = face.ok_or_else(|| null("GetGapEndPoints: a FaceUV value without a Face"))?;
            let s = b
                .face(f)?
                .surface
                .as_ref()
                .ok_or_else(|| null("GetGapEndPoints: face without surface"))?;
            if let Some(p) = ignored(s.evaluate_point(k, face_uv))? {
                put(&mut out, second, p);
            }
            out.count += 1;
        }
        Ok(out)
    }

    /// `GetGapEndPoints`: the two points bounding the gap (vertex point, edge curve
    /// points, face surface point, in that order).
    ///
    /// # Errors
    ///
    /// `SM_ERR` unless exactly two points were found; [`SolidError::InvalidInput`]
    /// where upstream dereferences null; [`SolidError::NotFound`] for a dangling id;
    /// [`SolidError::Unported`] for a missing UV trim curve.
    pub fn gap_end_points(&self, k: &Kernel, b: &mut Brep) -> Result<(Point3, Point3)> {
        let e = self.end_points(k, b)?;
        if e.count == 2 {
            Ok((e.point1, e.point2))
        } else {
            Err(SolidError::heal(OP, HealFailure::GapWithoutTwoEnds))
        }
    }

    /// The distance `CacheGap` stores: between the end points, whatever their count.
    fn end_point_distance(&self, k: &Kernel, b: &mut Brep) -> Result<f64> {
        let e = self.end_points(k, b)?;
        Ok(e.point1.distance(e.point2))
    }

    /// `CacheGap`: evaluates and stores the gap length (the end point status is
    /// ignored, as upstream).
    ///
    /// # Errors
    ///
    /// Those of [`Gap::gap_end_points`] but `SM_ERR`.
    pub fn cache_gap(&mut self, k: &Kernel, b: &mut Brep) -> Result<()> {
        let d = self.end_point_distance(k, b)?;
        *self.length_mut() = d;
        Ok(())
    }
}

// ---- gap array ------------------------------------------------------------------------

/// A list of gaps and the index of the longest one added (`SmGapArray`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GapArray {
    /// `m_lMaxGap3d`: the index of the longest gap added (`SM_BIG_ULONG` = `None`).
    max_gap_3d: Option<usize>,
    /// `m_sGaps`.
    gaps: Vec<Gap>,
}

impl GapArray {
    /// `SmGapArray()`: empty.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_gap_3d: None,
            gaps: Vec::new(),
        }
    }

    /// `operator[]`: the gap at `index`.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&Gap> {
        self.gaps.get(index)
    }

    /// `ReSet`: empties the list.
    pub fn reset(&mut self) {
        self.gaps.clear();
        self.max_gap_3d = None;
    }

    /// `GetSize`.
    #[must_use]
    pub fn len(&self) -> usize {
        self.gaps.len()
    }

    /// True when the list is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.gaps.is_empty()
    }

    /// `GetMaxGap`: the longest gap added.
    #[must_use]
    pub fn max_gap(&self) -> Option<&Gap> {
        self.max_gap_3d.and_then(|i| self.gaps.get(i))
    }

    /// `GetMaxGapLength`: its length, `0` without one.
    #[must_use]
    pub fn max_gap_length(&self) -> f64 {
        self.max_gap().map_or(0.0, Gap::length)
    }

    /// The index of the longest gap added (`m_lMaxGap3d`).
    #[must_use]
    pub const fn max_gap_index(&self) -> Option<usize> {
        self.max_gap_3d
    }

    /// `Add`: appends `gap`, noting it as the longest when it is longer than the
    /// current longest (or the first).
    pub fn add(&mut self, gap: Gap) {
        let longer = match self.max_gap() {
            None => true,
            Some(m) => gap.length() > m.length(),
        };
        if longer {
            self.max_gap_3d = Some(self.gaps.len());
        }
        self.gaps.push(gap);
    }

    /// Appends every gap exactly as sequential calls to [`Self::add`] (WR-90).
    ///
    /// Finite lengths retain the earliest maximum; nonfinite lengths follow the
    /// existing `add` comparison semantics, including a leading NaN staying selected.
    pub fn append(&mut self, other: &Self) {
        for gap in other.gaps.iter().copied() {
            self.add(gap);
        }
    }
}

// ---- gap samples ----------------------------------------------------------------------

/// The classification of a gap sample's drop (`SmGapDropType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GapDropType {
    /// `SM_GD_UNKNOWN`: uninitialised.
    #[default]
    Unknown,
    /// `SM_GD_NORMAL`: the gap runs along the other geometry's normal.
    Normal,
    /// `SM_GD_BOUNDARY`: the gap runs to the nearest other-geometry boundary point.
    Boundary,
    /// `SM_GD_NO_DROP`: no drop point was found.
    NoDrop,
}

impl GapDropType {
    /// The upstream enum value.
    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            Self::Unknown => 0,
            Self::Normal => 1,
            Self::Boundary => 2,
            Self::NoDrop => 3,
        }
    }
}

/// One sampled gap between two geometries (`SmGapSample`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GapSample {
    /// `m_eGapDropType`.
    drop_type: GapDropType,
    /// `m_sThisPos`.
    this_pos: Point3,
    /// `m_sOtherPos`.
    other_pos: Point3,
    /// `m_sTolPoint`.
    tol_point: Point3,
    /// `m_sThisParam`.
    this_param: Point2,
    /// `m_sOtherParam`.
    other_param: Point2,
    /// `m_sXSectTol3d`.
    xsect_tol_3d: f64,
    /// `m_bIsInTol`.
    is_in_tol: bool,
}

impl Default for GapSample {
    fn default() -> Self {
        Self::new(XSECT_TOL_3D)
    }
}

impl GapSample {
    /// A sample slot of a freshly sized `SmTArray<SmGapSample>` (memory set to `0`).
    pub const ZERO: Self = Self {
        drop_type: GapDropType::Unknown,
        this_pos: Vec3::new(0.0, 0.0, 0.0),
        other_pos: Vec3::new(0.0, 0.0, 0.0),
        tol_point: Vec3::new(0.0, 0.0, 0.0),
        this_param: Point2::new(0.0, 0.0),
        other_param: Point2::new(0.0, 0.0),
        xsect_tol_3d: 0.0,
        is_in_tol: false,
    };

    /// `SmGapSample(sXSectTol3d)`: uninitialised points, not in tolerance.
    #[must_use]
    pub const fn new(xsect_tol_3d: f64) -> Self {
        Self {
            drop_type: GapDropType::Unknown,
            this_pos: Vec3::UNDEF,
            other_pos: Vec3::UNDEF,
            tol_point: Vec3::UNDEF,
            this_param: Point2::UNDEF,
            other_param: Point2::UNDEF,
            xsect_tol_3d,
            is_in_tol: false,
        }
    }

    /// `GetGapDropType`.
    #[must_use]
    pub const fn drop_type(&self) -> GapDropType {
        self.drop_type
    }

    /// `GetThisPos`.
    #[must_use]
    pub const fn this_pos(&self) -> Point3 {
        self.this_pos
    }

    /// `GetOtherPos`.
    #[must_use]
    pub const fn other_pos(&self) -> Point3 {
        self.other_pos
    }

    /// `GetTolPoint`.
    #[must_use]
    pub const fn tol_point(&self) -> Point3 {
        self.tol_point
    }

    /// `GetThisParam()`.
    #[must_use]
    pub const fn this_param(&self) -> Point2 {
        self.this_param
    }

    /// `GetOtherParam()`.
    #[must_use]
    pub const fn other_param(&self) -> Point2 {
        self.other_param
    }

    /// `GetThisParam(lIndx)`: `x` for index `0`, else `y`.
    #[must_use]
    pub const fn this_param_at(&self, index: usize) -> f64 {
        if index == 0 {
            self.this_param.x
        } else {
            self.this_param.y
        }
    }

    /// `GetOtherParam(lIndx)`: `x` for index `0`, else `y`.
    #[must_use]
    pub const fn other_param_at(&self, index: usize) -> f64 {
        if index == 0 {
            self.other_param.x
        } else {
            self.other_param.y
        }
    }

    /// `GetXSectTol3d`.
    #[must_use]
    pub const fn xsect_tol_3d(&self) -> f64 {
        self.xsect_tol_3d
    }

    /// `IsInTol`.
    #[must_use]
    pub const fn is_in_tol(&self) -> bool {
        self.is_in_tol
    }

    /// `GetLength`: the distance between the end positions.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.this_pos.distance(self.other_pos)
    }

    /// `GetLengthSquared`.
    #[must_use]
    pub fn length_squared(&self) -> f64 {
        self.this_pos.distance_squared(self.other_pos)
    }

    /// `SetCanonical`: sets every value and recomputes the tolerance state.
    #[allow(clippy::too_many_arguments)]
    pub fn set_canonical(
        &mut self,
        this_pos: Point3,
        this_u: f64,
        this_v: f64,
        other_pos: Point3,
        other_u: f64,
        other_v: f64,
        drop_type: GapDropType,
        xsect_tol_3d: f64,
    ) {
        self.drop_type = drop_type;
        self.this_pos = this_pos;
        self.other_pos = other_pos;
        self.this_param = Point2::new(this_u, this_v);
        self.other_param = Point2::new(other_u, other_v);
        self.xsect_tol_3d = xsect_tol_3d;
        self.is_in_tol = false;
        self.set_tol_point();
    }

    /// `SetTolPoint`: when both positions are defined, whether the gap is within the
    /// tolerance and, when not, the point at the tolerance distance from this
    /// position towards the other.
    fn set_tol_point(&mut self) {
        let defined = |p: Point3| {
            p.x != UNDEF_DOUBLE && p.y != UNDEF_DOUBLE && p.z != UNDEF_DOUBLE && p.z != NOZ
        };
        // no work - m_sThisPos or m_sOtherPos still undefined
        if !(defined(self.this_pos) && defined(self.other_pos)) {
            return;
        }

        // locals
        if self.xsect_tol_3d <= 0.0 {
            self.xsect_tol_3d = XSECT_TOL_3D;
        }
        let tol_sq = (self.xsect_tol_3d * self.xsect_tol_3d).abs();
        let gap_sq = self.this_pos.distance_squared(self.other_pos);

        // check for in/out tolerance gaps
        self.is_in_tol = gap_sq <= tol_sq + self.xsect_tol_3d * EFF_ZERO;

        // Point at the tolerance bound
        if self.is_in_tol {
            self.tol_point.set_uninitialized();
        } else {
            let param = (tol_sq / gap_sq).sqrt();
            self.tol_point = (1.0 - param) * self.this_pos + param * self.other_pos;
        }
    }
}

// ---- gap functions --------------------------------------------------------------------

/// What a gap function samples from and to (`SmGapSampleType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapSampleType {
    /// `SM_GS_CRV_PT`.
    CrvPt,
    /// `SM_GS_CRV_CRV`.
    CrvCrv,
    /// `SM_GS_CRV_SRF`.
    CrvSrf,
    /// `SM_GS_SRF_PT`.
    SrfPt,
    /// `SM_GS_SRF_CRV`.
    SrfCrv,
    /// `SM_GS_SRF_SRF`.
    SrfSrf,
}

impl GapSampleType {
    /// True for the types sampling a curve (`SampleCntV` is always `1`).
    #[must_use]
    pub const fn is_curve(self) -> bool {
        matches!(self, Self::CrvPt | Self::CrvCrv | Self::CrvSrf)
    }
}

/// The geometry pair of a gap function (the members of its derived class).
#[derive(Debug, Clone, Copy)]
pub enum GapGeometry<'a> {
    /// `SmCrvPtGapFunction`: `m_pThisCurve`, `m_sOtherPoint`.
    CrvPt {
        /// This curve.
        curve: &'a Curve,
        /// The other point.
        point: Point3,
    },
    /// `SmCrvCrvGapFunction`: `m_pThisCurve`, `m_pOtherCurve`.
    CrvCrv {
        /// This curve.
        curve: &'a Curve,
        /// The other curve.
        other: &'a Curve,
    },
    /// `SmCrvSrfGapFunction`: `m_pThisCurve`, `m_pOtherSurface`.
    CrvSrf {
        /// This curve.
        curve: &'a Curve,
        /// The other surface.
        other: &'a Surface,
    },
    /// `SmSrfPtGapFunction`: `m_pThisSurface`, `m_sOtherPoint`.
    SrfPt {
        /// This surface.
        surface: &'a Surface,
        /// The other point.
        point: Point3,
    },
    /// `SmSrfCrvGapFunction`: `m_pThisSurface`, `m_pOtherCurve`.
    SrfCrv {
        /// This surface.
        surface: &'a Surface,
        /// The other curve.
        other: &'a Curve,
    },
    /// `SmSrfSrfGapFunction`: `m_pThisSurface`, `m_pOtherSurface`.
    SrfSrf {
        /// This surface.
        surface: &'a Surface,
        /// The other surface.
        other: &'a Surface,
    },
}

impl GapGeometry<'_> {
    /// The sample type of the pair.
    #[must_use]
    pub const fn sample_type(&self) -> GapSampleType {
        match self {
            Self::CrvPt { .. } => GapSampleType::CrvPt,
            Self::CrvCrv { .. } => GapSampleType::CrvCrv,
            Self::CrvSrf { .. } => GapSampleType::CrvSrf,
            Self::SrfPt { .. } => GapSampleType::SrfPt,
            Self::SrfCrv { .. } => GapSampleType::SrfCrv,
            Self::SrfSrf { .. } => GapSampleType::SrfSrf,
        }
    }
}

/// How far the samples of a gap function are computed (`m_bAreSamplesSet`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SamplesState {
    /// `FALSE`: not computed.
    NotSet,
    /// `TRUE`: all computed.
    Set,
    /// `UNSURE`: computed up to the first gap larger than the tolerance.
    UntilBigGap,
}

/// The gap function from one shape to another, approximated by a grid of gap samples
/// (`SmGapFunction` and its derived classes).
#[derive(Debug, Clone)]
pub struct GapFunction<'a> {
    /// The shapes (the derived class and its members; `m_eSampleType`).
    geometry: GapGeometry<'a>,
    /// `m_sXSectTol3d`.
    xsect_tol_3d: f64,
    /// `m_sSampleIvlU`.
    sample_ivl_u: Extent1d,
    /// `m_sSampleIvlV`.
    sample_ivl_v: Extent1d,
    /// `m_bAreSamplesSet`.
    samples_set: SamplesState,
    /// `m_bIsLocalNeighborhoodSet`.
    local_neighborhood_set: bool,
    /// `m_lSampleCntU`.
    sample_cnt_u: usize,
    /// `m_lSampleCntV`.
    sample_cnt_v: usize,
    /// `m_sSampleGaps`, row major.
    samples: Vec<GapSample>,
    /// `m_lMaxSampleIndex`.
    max_sample_index: usize,
    /// `m_lMinSampleIndex`.
    min_sample_index: usize,
    /// `m_bAllNormalGaps` (`None` = `UNSURE`).
    all_normal_gaps: Option<bool>,
    /// `m_sOtherIvlU`.
    other_ivl_u: Extent1d,
    /// `m_sOtherIvlV`.
    other_ivl_v: Extent1d,
}

/// `sm_AddUniqueGetOrderedIndex`: the index of `value` in the sorted `array`, inserting
/// it in order when no entry is within `SmTol::GetEffZeroParam()` of it.
pub fn add_unique_get_ordered_index(array: &mut Vec<f64>, value: f64) -> usize {
    let tol = eff_zero_param();
    // low work - no elements
    let (Some(&first), Some(&last)) = (array.first(), array.last()) else {
        array.push(value);
        return 0;
    };

    // low Work - element equal to 1st entry
    if are_same_to_tol(value, first, tol) {
        return 0;
    }

    // low Work - element less than 1st entry
    if value < first {
        array.insert(0, value);
        return 0;
    }

    // low Work - element greater than last entry (needed for 1 entry cases)
    if value > last {
        array.push(value);
        return array.len() - 1;
    }

    // low Work - element equal to last entry
    if are_same_to_tol(value, last, tol) {
        return array.len() - 1;
    }

    // 2 or more entries with the new element inside the entry range
    for ii in 1..array.len() {
        let Some(&a) = array.get(ii) else { break };
        // when new element already exists - return its index
        if are_same_to_tol(value, a, tol) {
            return ii;
        }
        // else if new element < rArray[ii] - insert value and return index value
        if value < a {
            array.insert(ii, value);
            return ii;
        }
    }

    // should never arrive here (upstream reports a bug and returns 0)
    0
}

/// The unique knots of a `GetKnots(rUniqueKnots, NULL, NULL)` call whose status is
/// ignored (empty on failure).
fn unique_knots(r: Result<(Vec<f64>, Vec<usize>)>) -> Result<Vec<f64>> {
    Ok(ignored(r)?.map(|(k, _)| k).unwrap_or_default())
}

/// Whether a valid sample interval represents one parameter value.
fn collapsed_sample_interval(interval: &Extent1d) -> Result<bool> {
    let length = interval.length();
    if !interval.min().is_finite()
        || !interval.max().is_finite()
        || !length.is_finite()
        || length < 0.0
    {
        return Err(SolidError::invalid_input(
            OP_GF,
            "the sample interval must have finite, ordered bounds",
        ));
    }
    Ok(length <= eff_zero_param())
}

/// Knot indices for a direction wider than the parameter tolerance.
fn sample_knot_range(knots: &mut Vec<f64>, interval: &Extent1d) -> (usize, usize) {
    let start = add_unique_get_ordered_index(knots, interval.min());
    let end = add_unique_get_ordered_index(knots, interval.max());
    if start == end {
        // Two ends more than one tolerance apart can both be within one tolerance
        // of an interior knot. Keep every interior crease and both actual ends;
        // distinct spline knots can be closer than the parameter tolerance.
        *knots = core::iter::once(interval.min())
            .chain(
                knots
                    .iter()
                    .copied()
                    .filter(|&knot| knot > interval.min() && knot < interval.max()),
            )
            .chain(core::iter::once(interval.max()))
            .collect();
        return (0, knots.len() - 1);
    }
    (start, end)
}

/// The samples per knot interval that give at least `count - 1` samples over
/// `intervals` intervals, an even number of at least 2.
fn samples_per_interval(count: usize, intervals: usize) -> Result<usize> {
    let want = count
        .checked_sub(1)
        .ok_or_else(|| SolidError::invalid_input(OP_GF, "zero sample count"))?;
    // integer number of samples per interval
    let mut per = want / intervals;
    // when rounded down (fewer samples than requested)
    if per * intervals < want {
        per += 1;
    }
    // at least 2 - guarantees interior samples of each interval
    if per < 2 {
        per += 1;
    }
    // even: one sample at the interval center and one at its end
    if per % 2 != 0 {
        per += 1;
    }
    Ok(per)
}

/// Samples the selected knot spans in the requested interval's normalized coordinates.
fn trimmed_span_values(
    knots: &[f64],
    interval: &Extent1d,
    per: usize,
    values: &mut [f64],
) -> Result<()> {
    let mut index = 1;
    for (i, span) in knots.windows(2).enumerate() {
        // The ordered-index lookup coalesces near-equal knots. Use the caller's
        // actual ends even when that lookup returned a nearby existing knot.
        let start = if i == 0 { interval.min() } else { at(span, 0)? };
        let end = if i + 2 == knots.len() {
            interval.max()
        } else {
            at(span, 1)?
        };
        let inc = (end - start) / per as f64;
        let mut val = start + inc;
        for _ in 0..per {
            set_at(values, index, (val - interval.min()) / interval.length())?;
            index += 1;
            val += inc;
        }
    }
    // Preserve exact ends rather than the last increment's accumulated rounding.
    set_at(values, 0, 0.0)?;
    let last = values
        .last_mut()
        .ok_or_else(|| SolidError::invalid_input(OP_GF, "no span samples"))?;
    *last = 1.0;
    Ok(())
}

fn too_many() -> SolidError {
    SolidError::invalid_input(OP_GF, "too many gap samples")
}

fn at(v: &[f64], i: usize) -> Result<f64> {
    v.get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP_GF, "sample index out of range"))
}

fn set_at(v: &mut [f64], i: usize, x: f64) -> Result<()> {
    *v.get_mut(i)
        .ok_or_else(|| SolidError::invalid_input(OP_GF, "sample index out of range"))? = x;
    Ok(())
}

/// A curve drop whose failing status upstream ignores (no success).
fn curve_drop(
    k: &Kernel,
    curve: &Curve,
    domain: &Extent1d,
    point: Point3,
    dist_tol: f64,
    guess: Option<f64>,
) -> Result<DroppedPoint> {
    Ok(ignored(curve.drop_point(
        k,
        domain,
        point,
        None,
        dist_tol,
        guess,
        SolverOperation::Minimize,
    ))?
    .unwrap_or_default())
}

/// `pSurface->DropPoint(pt, domain, pOptGuess, bSuccess, uv, dist, bIsMulti)`: success,
/// the drop parameters and distance; the status is ignored as upstream does.
fn surface_drop(
    k: &Kernel,
    surface: &Surface,
    point: Point3,
    domain: &Extent2d,
    guess: Option<Point2>,
) -> Result<(bool, Point2, f64)> {
    let opts = crate::surface::surface::p5::DropPointOptions {
        guess_uv: guess,
        ..Default::default()
    };
    // Upstream ignores the DropPoint status (no `SER`) and reads `bSuccess`/`dDist`
    // either way; on failure they keep their initial values (`FALSE`, the guess, `BIG_DOUBLE`).
    Ok(
        match ignored(surface.drop_point::<NoObject>(k, point, domain, &opts))? {
            Some(d) => (d.success, d.result_uv, d.gap),
            None => (false, guess.unwrap_or(Point2::UNDEF), BIG_DOUBLE),
        },
    )
}

/// Not upstream: the drop of `point` onto `surface` where it is a procedural blend whose net
/// does not answer the [`NetScope`] around the call ([`ProceduralBlend::net_answers`]), as
/// [`surface_drop`] answers it; `None` for any other surface, and where this finds no foot
/// (the caller then drops as upstream does).
///
/// Every point a drop evaluates on the definition is a station solve of its own. Upstream's
/// drop solves locally from `guess` (the previous sample's foot), and its global solve runs
/// after any local answer that moved from its guess without converging tightly, which is
/// every foot on the boundary of the blend's domain: a rail of the blend lies on that
/// boundary, so the edge/face gaps of its rails took a global solve on the definition per
/// sample. Here the drop is made on the net first, with the same guess and the same local
/// and global solves ([`surface_drop`] inside [`NetScope::with_net`]); its foot is within the
/// net's bound of the definition's. The definition's foot is then the local solve on the
/// definition from there, kept as [`drop_result_verdict`] keeps a local foot, and also where
/// it moved from the net's foot (upstream's global solve would look for a nearer foot: the
/// net's drop already did, and the two feet are within its bound). The answer is the
/// definition's own closest point, as before; only the search for where to start it runs
/// on the net.
///
/// [`ProceduralBlend::net_answers`]: crate::surface::procedural_blend::ProceduralBlend::net_answers
///
/// # Errors
///
/// The unported and cancelled errors of the drops and of the definition's evaluation.
pub(crate) fn blend_drop(
    k: &Kernel,
    surface: &Surface,
    point: Point3,
    domain: &Extent2d,
    guess: Option<Point2>,
) -> Result<Option<(bool, Point2, f64)>> {
    let SurfaceKind::ProceduralBlend(pb) = surface.kind() else {
        return Ok(None);
    };
    if pb.net_answers(k) {
        return Ok(None);
    }
    let (found, start, _) =
        NetScope::with_net(k, || surface_drop(k, surface, point, domain, guess))?;
    if !found || start == Point2::UNDEF || !start.x.is_finite() || !start.y.is_finite() {
        return Ok(None);
    }
    let Some(solve) = ignored(surface.local_point_solve::<NoObject>(
        k,
        domain,
        SolverOperation::Minimize,
        point,
        start,
    ))?
    else {
        return Ok(None);
    };
    if !solve.found {
        return Ok(None);
    }
    let end = &solve.solution.start;
    if drop_result_verdict(k, surface, domain, point, start, end)? == DropVerdict::Refused {
        return Ok(None);
    }
    let uv = Point2::new(end.param(0)?, end.param(1)?);
    Ok(Some((true, uv, end.solution_value)))
}

/// `Evaluate(dOtherU, 1, TRUE, sOtherPD, TRUE)` of a curve, status ignored: the point
/// and tangent, `SM_UNDEF_DOUBLE` on failure.
fn curve_point_tangent(k: &Kernel, curve: &Curve, t: f64) -> Result<[Vec3; 2]> {
    let d = ignored(curve.evaluate(k, t, 1, true, true))?.unwrap_or_default();
    Ok([
        d.first().copied().unwrap_or(Vec3::UNDEF),
        d.get(1).copied().unwrap_or(Vec3::UNDEF),
    ])
}

/// `Evaluate(uv, 1, 1, TRUE, TRUE, TRUE, sOtherPD[0], TRUE)` of a surface, status
/// ignored: the point and the two first partials, `SM_UNDEF_DOUBLE` on failure.
pub(crate) fn surface_point_partials(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
) -> Result<[Vec3; 3]> {
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: true,
    };
    if let Some(partials) = ignored(surface.plane_first_partials(k, uv))?.flatten() {
        return Ok(partials);
    }
    let d = ignored(surface.evaluate(k, uv, 1, 1, flags))?.unwrap_or_default();
    let get = |i: usize, j: usize| {
        d.get(i)
            .and_then(|r| r.get(j))
            .copied()
            .unwrap_or(Vec3::UNDEF)
    };
    Ok([get(0, 0), get(1, 0), get(0, 1)])
}

impl<'a> GapFunction<'a> {
    /// `SmGapFunction(eType, rXSectTol3d, rSampleIvlU, rSampleIvlV, lSampleCntU,
    /// lSampleCntV)`.
    fn base(
        geometry: GapGeometry<'a>,
        xsect_tol_3d: f64,
        sample_ivl_u: Extent1d,
        sample_ivl_v: Extent1d,
        sample_cnt_u: usize,
        sample_cnt_v: usize,
    ) -> Self {
        let mut g = Self {
            geometry,
            xsect_tol_3d,
            sample_ivl_u,
            sample_ivl_v,
            samples_set: SamplesState::NotSet,
            local_neighborhood_set: false,
            sample_cnt_u: 0,
            sample_cnt_v: 0,
            samples: Vec::new(),
            max_sample_index: 0,
            min_sample_index: 0,
            all_normal_gaps: None,
            other_ivl_u: Extent1d::new(),
            other_ivl_v: Extent1d::new(),
        };
        g.set_sample_cnt(sample_cnt_u, sample_cnt_v);
        g
    }

    /// A curve-type gap function over `this_ivl` (the second interval is `[0, 1]`).
    fn curve_based(
        geometry: GapGeometry<'a>,
        xsect_tol_3d: f64,
        this_ivl: &Extent1d,
        sample_cnt_u: usize,
    ) -> Self {
        let mut g = Self::base(
            geometry,
            xsect_tol_3d,
            *this_ivl,
            *this_ivl,
            sample_cnt_u,
            1,
        );
        g.sample_ivl_v = Extent1d::from_raw(0.0, 1.0);
        g
    }

    /// `SmCrvPtGapFunction(rXSectTol3d, pThisCurve, rThisIvl, pOtherPoint, lSampleCntU)`
    /// (upstream default count `20`).
    #[must_use]
    pub fn crv_pt(
        xsect_tol_3d: f64,
        curve: &'a Curve,
        this_ivl: &Extent1d,
        point: Point3,
        sample_cnt_u: usize,
    ) -> Self {
        Self::curve_based(
            GapGeometry::CrvPt { curve, point },
            xsect_tol_3d,
            this_ivl,
            sample_cnt_u,
        )
    }

    /// `SmCrvCrvGapFunction(rXSectTol3d, pThisCurve, rThisIvl, pOtherCurve,
    /// lSampleCntU)` (upstream default count `20`).
    #[must_use]
    pub fn crv_crv(
        xsect_tol_3d: f64,
        curve: &'a Curve,
        this_ivl: &Extent1d,
        other: &'a Curve,
        sample_cnt_u: usize,
    ) -> Self {
        Self::curve_based(
            GapGeometry::CrvCrv { curve, other },
            xsect_tol_3d,
            this_ivl,
            sample_cnt_u,
        )
    }

    /// `SmCrvSrfGapFunction(rXSectTol3d, pThisCurve, rThisIvl, pOtherSurface,
    /// lSampleCntU)` (upstream default count `20`).
    #[must_use]
    pub fn crv_srf(
        xsect_tol_3d: f64,
        curve: &'a Curve,
        this_ivl: &Extent1d,
        other: &'a Surface,
        sample_cnt_u: usize,
    ) -> Self {
        Self::curve_based(
            GapGeometry::CrvSrf { curve, other },
            xsect_tol_3d,
            this_ivl,
            sample_cnt_u,
        )
    }

    /// `SmSrfPtGapFunction(rXSectTol3d, pThisSurface, rThisDomain, pOtherPoint,
    /// lSampleCntU)` (one sample in `v`; upstream default count `20`).
    #[must_use]
    pub fn srf_pt(
        xsect_tol_3d: f64,
        surface: &'a Surface,
        this_domain: &Extent2d,
        point: Point3,
        sample_cnt_u: usize,
    ) -> Self {
        Self::base(
            GapGeometry::SrfPt { surface, point },
            xsect_tol_3d,
            Extent1d::from_raw(this_domain.u_min(), this_domain.u_max()),
            Extent1d::from_raw(this_domain.v_min(), this_domain.v_max()),
            sample_cnt_u,
            1,
        )
    }

    /// `SmSrfCrvGapFunction(rXSectTol3d, pThisSurface, rThisDomain, pOtherCurve,
    /// lSampleCntU)` (one sample in `v`; upstream default count `20`).
    #[must_use]
    pub fn srf_crv(
        xsect_tol_3d: f64,
        surface: &'a Surface,
        this_domain: &Extent2d,
        other: &'a Curve,
        sample_cnt_u: usize,
    ) -> Self {
        Self::base(
            GapGeometry::SrfCrv { surface, other },
            xsect_tol_3d,
            Extent1d::from_raw(this_domain.u_min(), this_domain.u_max()),
            Extent1d::from_raw(this_domain.v_min(), this_domain.v_max()),
            sample_cnt_u,
            1,
        )
    }

    /// `SmSrfSrfGapFunction(rXSectTol3d, pThisSurface, rThisDomain, pOtherSurface,
    /// lSampleCntU, lSampleCntV)` (upstream default counts `20`, `20`).
    #[must_use]
    pub fn srf_srf(
        xsect_tol_3d: f64,
        surface: &'a Surface,
        this_domain: &Extent2d,
        other: &'a Surface,
        sample_cnt_u: usize,
        sample_cnt_v: usize,
    ) -> Self {
        Self::base(
            GapGeometry::SrfSrf { surface, other },
            xsect_tol_3d,
            Extent1d::from_raw(this_domain.u_min(), this_domain.u_max()),
            Extent1d::from_raw(this_domain.v_min(), this_domain.v_max()),
            sample_cnt_u,
            sample_cnt_v,
        )
    }

    // ---- simple access ------------------------------------------------------------

    /// The shapes.
    #[must_use]
    pub const fn geometry(&self) -> &GapGeometry<'a> {
        &self.geometry
    }

    /// `GetSampleType`.
    #[must_use]
    pub const fn sample_type(&self) -> GapSampleType {
        self.geometry.sample_type()
    }

    /// `GetXSectTol3d` (and the obsolete `GetTol`).
    #[must_use]
    pub const fn xsect_tol_3d(&self) -> f64 {
        self.xsect_tol_3d
    }

    /// `SetXSectTol3d`: a different tolerance invalidates the samples.
    pub fn set_xsect_tol_3d(&mut self, xsect_tol_3d: f64) {
        if xsect_tol_3d != self.xsect_tol_3d {
            self.xsect_tol_3d = xsect_tol_3d;
            self.samples_set = SamplesState::NotSet;
            self.local_neighborhood_set = false;
        }
    }

    /// `GetSampleCntU`.
    #[must_use]
    pub const fn sample_cnt_u(&self) -> usize {
        self.sample_cnt_u
    }

    /// `GetSampleCntV`.
    #[must_use]
    pub const fn sample_cnt_v(&self) -> usize {
        self.sample_cnt_v
    }

    /// `AreSamplesSet`.
    #[must_use]
    pub const fn samples_state(&self) -> SamplesState {
        self.samples_set
    }

    /// The samples computed so far (`m_sSampleGaps`, row major; slots not yet
    /// evaluated are [`GapSample::ZERO`]).
    #[must_use]
    pub fn samples(&self) -> &[GapSample] {
        &self.samples
    }

    /// `m_lMaxSampleIndex`.
    #[must_use]
    pub const fn max_sample_index(&self) -> usize {
        self.max_sample_index
    }

    /// `m_lMinSampleIndex`.
    #[must_use]
    pub const fn min_sample_index(&self) -> usize {
        self.min_sample_index
    }

    /// `GetAllNormalGaps` (`None` = `UNSURE`, before any build).
    #[must_use]
    pub const fn all_normal_gaps(&self) -> Option<bool> {
        self.all_normal_gaps
    }

    /// `GetOtherIvlU`: the other parameters' `u` range over the samples.
    #[must_use]
    pub const fn other_ivl_u(&self) -> &Extent1d {
        &self.other_ivl_u
    }

    /// `GetOtherIvlV`.
    #[must_use]
    pub const fn other_ivl_v(&self) -> &Extent1d {
        &self.other_ivl_v
    }

    /// `GetThisIvlU`.
    #[must_use]
    pub const fn this_ivl_u(&self) -> &Extent1d {
        &self.sample_ivl_u
    }

    /// `GetThisIvlV`.
    #[must_use]
    pub const fn this_ivl_v(&self) -> &Extent1d {
        &self.sample_ivl_v
    }

    /// `GetThisCurve`.
    #[must_use]
    pub const fn this_curve(&self) -> Option<&'a Curve> {
        match self.geometry {
            GapGeometry::CrvPt { curve, .. }
            | GapGeometry::CrvCrv { curve, .. }
            | GapGeometry::CrvSrf { curve, .. } => Some(curve),
            _ => None,
        }
    }

    /// `GetThisSurface`.
    #[must_use]
    pub const fn this_surface(&self) -> Option<&'a Surface> {
        match self.geometry {
            GapGeometry::SrfPt { surface, .. }
            | GapGeometry::SrfCrv { surface, .. }
            | GapGeometry::SrfSrf { surface, .. } => Some(surface),
            _ => None,
        }
    }

    /// `GetOtherCurve`.
    #[must_use]
    pub const fn other_curve(&self) -> Option<&'a Curve> {
        match self.geometry {
            GapGeometry::CrvCrv { other, .. } | GapGeometry::SrfCrv { other, .. } => Some(other),
            _ => None,
        }
    }

    /// `GetOtherSurface`.
    #[must_use]
    pub const fn other_surface(&self) -> Option<&'a Surface> {
        match self.geometry {
            GapGeometry::CrvSrf { other, .. } | GapGeometry::SrfSrf { other, .. } => Some(other),
            _ => None,
        }
    }

    /// `GetOtherPoint`.
    #[must_use]
    pub const fn other_point(&self) -> Option<Point3> {
        match self.geometry {
            GapGeometry::CrvPt { point, .. } | GapGeometry::SrfPt { point, .. } => Some(point),
            _ => None,
        }
    }

    /// `SetSampleCnt(lSampleCntU, lSampleCntV)` (upstream defaults `20`, `1`): a
    /// changed count invalidates the samples; curve-type functions keep one sample in
    /// `v`.
    pub fn set_sample_cnt(&mut self, sample_cnt_u: usize, sample_cnt_v: usize) {
        // when CntU needs changing
        if self.sample_cnt_u != sample_cnt_u {
            self.sample_cnt_u = sample_cnt_u;
            self.samples_set = SamplesState::NotSet;
        }

        // When GapFunction has a Curve ThisGeometry - set CntV = 1
        if self.sample_type().is_curve() {
            self.sample_cnt_v = 1;
        }
        // else when CntV needs changing
        else if self.sample_cnt_v != sample_cnt_v {
            self.sample_cnt_v = sample_cnt_v;
            self.samples_set = SamplesState::NotSet;
        }
    }

    // ---- samples ------------------------------------------------------------------

    /// `GetMaxIndexSample`: builds the samples (up to the first gap larger than the
    /// tolerance when `stop_after_big_gap`) and returns the index of the longest.
    ///
    /// # Errors
    ///
    /// Those of [`GapFunction::build_sample_set`].
    pub fn max_index_sample(&mut self, k: &Kernel, stop_after_big_gap: bool) -> Result<usize> {
        self.build_sample_set(k, stop_after_big_gap)?;
        Ok(self.max_sample_index)
    }

    /// `GetMaxGapSample`: builds the samples and returns the longest.
    ///
    /// # Errors
    ///
    /// Those of [`GapFunction::build_sample_set`].
    pub fn max_gap_sample(&mut self, k: &Kernel, stop_after_big_gap: bool) -> Result<&GapSample> {
        let i = self.max_index_sample(k, stop_after_big_gap)?;
        self.samples
            .get(i)
            .ok_or_else(|| SolidError::invalid_input(OP_GF, "no gap samples"))
    }

    /// The normalised sample parameters `[u0 .. un v0 .. vm]` of `BuildSampleSet`,
    /// adjusting the sample counts of B-spline geometry so that the ends and center of
    /// every knot interval are sampled.
    fn sample_normalized_values(&mut self, k: &Kernel) -> Result<Vec<f64>> {
        let this_curve = self.this_curve();
        let this_surface = self.this_surface();
        let is_bspline = this_curve.is_some_and(|c| c.is_kind_of(BSPLINE_CURVE_TYPE))
            || match this_surface {
                Some(s) => s.is_kind_of(B_SPLINE_SURFACE_TYPE)?,
                None => false,
            };
        if self.sample_cnt_u == 0 || self.sample_cnt_v == 0 {
            return Err(SolidError::invalid_input(OP_GF, "zero sample count"));
        }
        let collapsed_u = collapsed_sample_interval(&self.sample_ivl_u)?;
        let collapsed_v = this_surface.is_some() && collapsed_sample_interval(&self.sample_ivl_v)?;
        if collapsed_u {
            self.sample_cnt_u = 1;
        }
        if collapsed_v {
            self.sample_cnt_v = 1;
        }

        let cnt = |u: usize, v: usize| -> Result<usize> {
            let n = u.checked_add(v).ok_or_else(too_many)?;
            if u.checked_mul(v).is_none_or(|t| t > MAX_SAMPLES) {
                return Err(too_many());
            }
            Ok(n)
        };

        // When ThisGeometry is BSpline geometry adjust sample counts and sample UV
        // values to make sure the ends and center of every knot span are sampled
        if !is_bspline {
            // This Geometry is not a BSpline - even stride sampling
            let (cu, cv) = (self.sample_cnt_u, self.sample_cnt_v);
            let mut vals = vec![0.0; cnt(cu, cv)?];

            // boundary values - set to avoid numerical tolerances
            set_at(&mut vals, 0, 0.0)?;
            if !collapsed_u {
                set_at(&mut vals, cu - 1, 1.0)?;
            }
            set_at(&mut vals, cu, 0.0)?;
            if cv > 1 {
                set_at(&mut vals, cu + cv - 1, 1.0)?;
            }

            // for every internal U value - NaturalInterval even stride sampling
            // (upstream: for(ii=2,jj=1;ii<CntU;ii++,jj++))
            for jj in 1..cu.saturating_sub(1) {
                set_at(&mut vals, jj, jj as f64 / (cu - 1) as f64)?;
            }

            // for every internal V value, normalized by its own index (upstream divides
            // the array index, which includes the U count, WR-88)
            // (upstream: for(ii=2,jj=CntU+1;ii<CntV;ii++,jj++))
            for jj in cu + 1..(cu + cv).saturating_sub(1) {
                set_at(&mut vals, jj, (jj - cu) as f64 / (cv - 1) as f64)?;
            }
            return Ok(vals);
        }

        // Get Spline U (and V) Knots
        let (mut knots_u, mut knots_v) = match (this_curve, this_surface) {
            (Some(c), _) => (unique_knots(c.knots(k, None))?, vec![0.0]),
            (None, Some(s)) => (
                unique_knots(s.knots_with_nurb(k, SurfParamType::U, None))?,
                unique_knots(s.knots_with_nurb(k, SurfParamType::V, None))?,
            ),
            (None, None) => return Err(SolidError::invalid_input(OP_GF, "no this geometry")),
        };

        // Get UniqueKnots index values for the sample interval end points
        let (start_u, end_u) = if collapsed_u {
            (0, 0)
        } else {
            sample_knot_range(&mut knots_u, &self.sample_ivl_u)
        };
        let (mut start_v, mut end_v) = (0, 0);
        if this_surface.is_some() && !collapsed_v {
            (start_v, end_v) = sample_knot_range(&mut knots_v, &self.sample_ivl_v);
        }

        // Every varying direction must have at least one knot interval.
        if !((collapsed_u || end_u > start_u)
            && (this_surface.is_none() || collapsed_v || end_v > start_v))
        {
            return Err(SolidError::heal(OP_GF, HealFailure::EmptySampleInterval));
        }
        let ivl_cnt_u = end_u - start_u;
        let ivl_cnt_v = end_v - start_v;

        // U dir interval sample counts
        let per_u = if collapsed_u {
            0
        } else {
            samples_per_interval(self.sample_cnt_u, ivl_cnt_u)?
        };
        self.sample_cnt_u = per_u
            .checked_mul(ivl_cnt_u)
            .and_then(|n| n.checked_add(1))
            .ok_or_else(too_many)?;

        // V dir interval sample counts (surfaces)
        let mut per_v = 1;
        if this_surface.is_some() && !collapsed_v {
            per_v = samples_per_interval(self.sample_cnt_v, ivl_cnt_v)?;
            self.sample_cnt_v = per_v
                .checked_mul(ivl_cnt_v)
                .and_then(|n| n.checked_add(1))
                .ok_or_else(too_many)?;
        }
        let (cu, cv) = (self.sample_cnt_u, self.sample_cnt_v);
        let mut vals = vec![0.0; cnt(cu, cv)?];

        // The samples cover the requested interval's knot spans and its exact end points
        // (upstream remaps the first spans from the whole knot range, WR-89).
        let (values_u, values_v) = vals
            .split_at_mut_checked(cu)
            .ok_or_else(|| SolidError::invalid_input(OP_GF, "bad U sample count"))?;
        if !collapsed_u {
            let spans_u = knots_u
                .get(start_u..=end_u)
                .ok_or_else(|| SolidError::invalid_input(OP_GF, "bad U knot span range"))?;
            trimmed_span_values(spans_u, &self.sample_ivl_u, per_u, values_u)?;
        }
        if this_surface.is_some() && !collapsed_v {
            let spans_v = knots_v
                .get(start_v..=end_v)
                .ok_or_else(|| SolidError::invalid_input(OP_GF, "bad V knot span range"))?;
            trimmed_span_values(spans_v, &self.sample_ivl_v, per_v, values_v)?;
        }
        Ok(vals)
    }

    /// `BuildSampleSet`: evaluates the grid of gap samples (row major, `v` rows of
    /// `u` samples, each drop guessed from the previous sample), the longest and
    /// shortest, whether all gaps are normal and the range of the other parameters.
    /// Does nothing when the samples are already (partly) set. With
    /// `stop_after_big_gap` it stops at the first gap larger than the tolerance.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a zero sample count or more than
    /// [`MAX_SAMPLES`] samples, or an inverted or non-finite sample interval;
    /// [`SolidError::Unported`] from [`GapFunction::evaluate`]. A direction no wider
    /// than the parameter tolerance is sampled at its lower endpoint once.
    pub fn build_sample_set(&mut self, k: &Kernel, stop_after_big_gap: bool) -> Result<()> {
        // no work - samples already set or already have a gap bigger than tol
        if self.samples_set != SamplesState::NotSet {
            return Ok(());
        }

        let vals = self.sample_normalized_values(k)?;
        let (cu, cv) = (self.sample_cnt_u, self.sample_cnt_v);

        // Set memory in m_sSampleGaps (SetSize: new slots zeroed)
        let n = cu.checked_mul(cv).ok_or_else(too_many)?;
        let mut samples = core::mem::take(&mut self.samples);
        samples.truncate(n);
        samples.resize(n, GapSample::ZERO);

        let r = self.evaluate_samples(k, &vals, &mut samples, stop_after_big_gap);
        self.samples = samples;
        r
    }

    /// Not upstream (#18325): this curve and the other surface's natural domain when the
    /// curve is a curve on a surface (`SmCrvOnSurf`) whose surface is the other surface, a
    /// B-spline equal to it degree for degree, knot for knot and control point for control
    /// point. The curve's point at `t` is then that surface's point at the curve's own
    /// surface parameters there by construction (the curve evaluates its UV curve, then the
    /// surface), so, when they lie in the domain, they are the exact foot of the point, at
    /// distance `0` ([`Self::evaluate_samples`] seeds the drop with them). `None` for any
    /// other geometry. Checked once per sample set.
    ///
    /// Upstream seeds every drop with the previous sample's foot, and the closest-point
    /// solve stops within its convergence tolerance of the foot (about `1e-13` in `uv`
    /// for the natural trims of #18325), so a curve lying on the surface reported a gap
    /// of about `1e-12` rather than `0`.
    fn own_surface(&self, k: &Kernel) -> Result<Option<(&'a CrvOnSurf, Extent2d)>> {
        let GapGeometry::CrvSrf { curve, other } = self.geometry else {
            return Ok(None);
        };
        let CurveKind::CrvOnSurf(cos) = curve.kind() else {
            return Ok(None);
        };
        let (SurfaceKind::BSpline(a), SurfaceKind::BSpline(b)) =
            (cos.surface().kind(), other.kind())
        else {
            return Ok(None);
        };
        let (Some(a), Some(b)) = (a.gw_nurb(), b.gw_nurb()) else {
            return Ok(None);
        };
        let same = a.degrees() == b.degrees()
            && a.u_knots() == b.u_knots()
            && a.v_knots() == b.v_knots()
            && a.cpts() == b.cpts();
        if !same {
            return Ok(None);
        }
        Ok(Some((cos, other.natural_uv_domain_with_nurb(k)?)))
    }

    /// The sample loop of `BuildSampleSet`.
    fn evaluate_samples(
        &mut self,
        k: &Kernel,
        vals: &[f64],
        samples: &mut [GapSample],
        stop_after_big_gap: bool,
    ) -> Result<()> {
        let (cu, cv) = (self.sample_cnt_u, self.sample_cnt_v);
        let use_v = matches!(
            self.sample_type(),
            GapSampleType::CrvSrf | GapSampleType::SrfSrf
        );
        let mut last: Option<usize> = None;
        let own = self.own_surface(k)?;

        // iteration statistics
        let mut min_gap = BIG_DOUBLE;
        let mut max_gap = -BIG_DOUBLE;
        self.all_normal_gaps = Some(true);
        self.other_ivl_u.init();
        self.other_ivl_v.init();

        // for every sample point row
        for jj in 0..cv {
            if jj > 0 {
                last = Some((jj - 1) * cu);
            }
            let this_v = self.sample_ivl_v.evaluate(at(vals, cu + jj)?);
            let row = jj * cu;

            // for every sample point col entry
            for ii in 0..cu {
                if ii > 0 {
                    last = Some(row + ii - 1);
                }
                let this_u = self.sample_ivl_u.evaluate(at(vals, ii)?);

                // the previous sample's other parameters guess this drop
                let prev = match last {
                    Some(i) => Some(
                        *samples
                            .get(i)
                            .ok_or_else(|| SolidError::invalid_input(OP_GF, "bad sample"))?,
                    ),
                    None => None,
                };
                let mut guess_u = prev.map(|s| s.other_param.x);
                let mut guess_v = if use_v {
                    prev.map(|s| s.other_param.y)
                } else {
                    None
                };
                // not upstream (#18325): a curve on the other surface itself is seeded at
                // its own surface parameters, the exact foot of its point
                if let Some((cos, domain)) = &own {
                    let uv = cos.evaluate_uv_point(k, this_u)?;
                    if domain.contains_point(uv, 0.0) {
                        (guess_u, guess_v) = (Some(uv.x), Some(uv.y));
                    }
                }

                let idx = row + ii;
                let slot = samples
                    .get_mut(idx)
                    .ok_or_else(|| SolidError::invalid_input(OP_GF, "bad sample"))?;
                self.evaluate(k, this_u, this_v, slot, guess_u, guess_v)?;
                let s = *slot;

                // note when a NonNormal Gap was found
                if s.drop_type != GapDropType::Normal {
                    self.all_normal_gaps = Some(false);
                }

                // accumulate the drop Domain when the other object is a curve or surface
                if self.other_point().is_none() {
                    self.other_ivl_u.add_value(s.other_param.x);
                    if self.other_surface().is_some() {
                        self.other_ivl_v.add_value(s.other_param.y);
                    }
                }

                // save min and max indices
                let gap = s.length();
                if gap > max_gap {
                    max_gap = gap;
                    self.max_sample_index = idx;
                }
                if gap < min_gap {
                    min_gap = gap;
                    self.min_sample_index = idx;
                }

                // when asked - quit at the 1st out of tol gap
                if stop_after_big_gap && gap > self.xsect_tol_3d {
                    self.samples_set = SamplesState::UntilBigGap;
                    return Ok(());
                }
            }
        }

        // remember the work
        self.samples_set = SamplesState::Set;
        Ok(())
    }

    /// `Evaluate`: the gap from this shape at `(this_u, this_v)` (`this_v` only for
    /// surfaces) to the other shape, written into `sample` (`SetCanonical`). Drops to
    /// a curve or surface start from the guesses when given (a surface needs both)
    /// and fall back to a global drop when that fails or lands too far away or on the
    /// boundary out of tolerance; a failed drop gives a zero gap of type
    /// [`GapDropType::NoDrop`].
    ///
    /// # Errors
    ///
    /// Those of the geometry evaluations and drops. Unported calls propagate; other
    /// failures are ignored, as upstream.
    pub fn evaluate(
        &self,
        k: &Kernel,
        this_u: f64,
        this_v: f64,
        sample: &mut GapSample,
        guess_u: Option<f64>,
        guess_v: Option<f64>,
    ) -> Result<()> {
        let tol = self.xsect_tol_3d;
        match self.geometry {
            GapGeometry::CrvPt { curve, point } => {
                let this_pos = point_or_undef(curve.evaluate_point(k, this_u))?;
                sample.set_canonical(
                    this_pos,
                    this_u,
                    0.0,
                    point,
                    0.0,
                    0.0,
                    GapDropType::Normal,
                    tol,
                );
            }
            GapGeometry::SrfPt { surface, point } => {
                let this_pos =
                    point_or_undef(surface.evaluate_point(k, Point2::new(this_u, this_v)))?;
                sample.set_canonical(
                    this_pos,
                    this_u,
                    this_v,
                    point,
                    0.0,
                    0.0,
                    GapDropType::Normal,
                    tol,
                );
            }
            GapGeometry::CrvCrv { curve, other } => {
                let this_pos = point_or_undef(curve.evaluate_point(k, this_u))?;
                self.evaluate_to_curve(k, this_pos, this_u, 0.0, other, sample, guess_u)?;
            }
            GapGeometry::SrfCrv { surface, other } => {
                let this_pos =
                    point_or_undef(surface.evaluate_point(k, Point2::new(this_u, this_v)))?;
                self.evaluate_to_curve(k, this_pos, this_u, this_v, other, sample, guess_u)?;
            }
            GapGeometry::CrvSrf { curve, other } => {
                let this_pos = point_or_undef(curve.evaluate_point(k, this_u))?;
                self.evaluate_to_surface(
                    k, this_pos, this_u, 0.0, other, sample, guess_u, guess_v,
                )?;
            }
            GapGeometry::SrfSrf { surface, other } => {
                let this_pos =
                    point_or_undef(surface.evaluate_point(k, Point2::new(this_u, this_v)))?;
                self.evaluate_to_surface(
                    k, this_pos, this_u, this_v, other, sample, guess_u, guess_v,
                )?;
            }
        }
        Ok(())
    }

    /// The drop to the other curve of `SmCrvCrvGapFunction::Evaluate` and
    /// `SmSrfCrvGapFunction::Evaluate`.
    #[allow(clippy::too_many_arguments)]
    fn evaluate_to_curve(
        &self,
        k: &Kernel,
        this_pos: Point3,
        this_u: f64,
        this_v: f64,
        other: &Curve,
        sample: &mut GapSample,
        guess_u: Option<f64>,
    ) -> Result<()> {
        let tol = self.xsect_tol_3d;
        // Drop point to ToGeometry (GetTol(): distance between close solutions)
        let dist_tol = self.xsect_tol_3d;
        let domain = other.natural_interval();
        let mut d = curve_drop(k, other, &domain, this_pos, dist_tol, guess_u)?;

        // If we don't like the result of the drop with a guess, try without a guess
        let try_global = guess_u.is_some()
            && (!d.success
                || d.distance > tol * 100.0
                || (d.distance > tol && domain.is_value_on_boundary(d.parameter, EFF_ZERO).0));
        if try_global {
            d = curve_drop(k, other, &domain, this_pos, dist_tol, None)?;
        }

        // set output
        if d.success {
            // Other Curve dropped point Eval
            let pd = curve_point_tangent(k, other, d.parameter)?;
            let [p0, p1] = pd;
            let gap = p0 - this_pos;
            let drop_type = if !domain.is_value_on_boundary(d.parameter, EFF_ZERO).0
                || gap.length_squared() < EFF_ZERO_SQ
                || p1.is_perpendicular_to(gap, 0.5)
            {
                GapDropType::Normal
            } else {
                GapDropType::Boundary
            };
            sample.set_canonical(
                this_pos,
                this_u,
                this_v,
                p0,
                d.parameter,
                0.0,
                drop_type,
                tol,
            );
        } else {
            // failed to drop - load a zero length gap vector
            sample.set_canonical(
                this_pos,
                this_u,
                this_v,
                this_pos,
                other.natural_interval().min(),
                0.0,
                GapDropType::NoDrop,
                tol,
            );
        }
        Ok(())
    }

    /// The drop to the other surface of `SmCrvSrfGapFunction::Evaluate` and
    /// `SmSrfSrfGapFunction::Evaluate`.
    #[allow(clippy::too_many_arguments)]
    fn evaluate_to_surface(
        &self,
        k: &Kernel,
        this_pos: Point3,
        this_u: f64,
        this_v: f64,
        other: &Surface,
        sample: &mut GapSample,
        guess_u: Option<f64>,
        guess_v: Option<f64>,
    ) -> Result<()> {
        let tol = self.xsect_tol_3d;
        // Drop point to ToGeometry
        let guess = match (guess_u, guess_v) {
            (Some(u), Some(v)) => Some(Point2::new(u, v)),
            _ => None,
        };
        let domain = other.natural_uv_domain_with_nurb(k)?;
        // (not upstream: a procedural blend's drop is searched on its net, [`blend_drop`])
        let (mut success, mut uv, mut dist) = match blend_drop(k, other, this_pos, &domain, guess)?
        {
            Some(found) => found,
            None => surface_drop(k, other, this_pos, &domain, guess)?,
        };

        // If we don't like the result of the drop with a guess, try without a guess
        let try_global = guess.is_some()
            && (!success
                || dist > tol * 100.0
                || (dist > tol && domain.is_point_on_boundary(uv, EFF_ZERO).0));
        if try_global {
            (success, uv, dist) = surface_drop(k, other, this_pos, &domain, None)?;
        }
        let _ = dist;

        // set output
        if success {
            // Other Surface dropped point Eval
            let [p, du, dv] = surface_point_partials(k, other, uv)?;
            let gap = p - this_pos;
            let drop_type = if !domain.is_point_on_boundary(uv, EFF_ZERO).0
                || gap.length_squared() < EFF_ZERO_SQ
                || (du.is_perpendicular_to(gap, 0.5) && dv.is_perpendicular_to(gap, 0.5))
            {
                GapDropType::Normal
            } else {
                GapDropType::Boundary
            };
            sample.set_canonical(this_pos, this_u, this_v, p, uv.x, uv.y, drop_type, tol);
        } else {
            // failed to drop - load a zero length gap vector
            let min = other.natural_uv_domain_with_nurb(k)?.min();
            sample.set_canonical(
                this_pos,
                this_u,
                this_v,
                this_pos,
                min.x,
                min.y,
                GapDropType::NoDrop,
                tol,
            );
        }
        Ok(())
    }

    /// Net-accelerated sampled upper bound for a `CrvSrf` gap function against `limit`
    /// (not upstream): evaluates the exact same sample parameters `sample_normalized_values`
    /// that [`Self::crv_srf_gap`] samples, bounding each sample against `other`'s certified
    /// B-spline net `N` (`|S(u, v) - N(u, v)| <= bound`) using `uv_trim` as a zero-drop
    /// candidate witness first and falling back to a drop on `N`. By the triangle inequality,
    /// any in-domain witness `(u, v)` proves at that sample parameter that
    /// `min_{uv} |P - S(uv)| <= |P - S(u, v)| <= |P - N(u, v)| + bound`.
    ///
    /// This is a **sampled measurement** matching `crv_srf_gap`'s sample set, NOT a full-span
    /// curve-to-surface enclosure (`docs/validity-and-tolerances.md` §10). Returns
    /// `Ok(Some(max_upper))` only when every sampled parameter is bounded `<= limit`; returns
    /// `Ok(None)` as soon as any sample cannot be bounded, so the caller falls back to `S`.
    pub(crate) fn sampled_crv_srf_upper_bound_on_net(
        &mut self,
        k: &Kernel,
        uv_trim: Option<&Curve>,
        bound: f64,
        limit: f64,
    ) -> Result<Option<f64>> {
        let GapGeometry::CrvSrf { curve, other } = self.geometry else {
            return Ok(None);
        };
        if !(bound.is_finite() && bound >= 0.0 && limit.is_finite() && bound <= limit) {
            return Ok(None);
        }
        let vals = self.sample_normalized_values(k)?;
        let cu = self.sample_cnt_u;
        let domain = other.natural_uv_domain_with_nurb(k)?;
        let tol = self.xsect_tol_3d;
        let mut max_upper = 0.0_f64;
        let mut guess: Option<Point2> = None;

        for ii in 0..cu {
            let this_u = self.sample_ivl_u.evaluate(at(&vals, ii)?);
            let Some(this_pos) = ignored(curve.evaluate_point(k, this_u))? else {
                return Ok(None);
            };
            if !(this_pos.x.is_finite() && this_pos.y.is_finite() && this_pos.z.is_finite()) {
                return Ok(None);
            }
            let mut sample_upper: Option<f64> = None;

            if let Some(trim) = uv_trim {
                if trim.natural_interval().contains_value(this_u, EFF_ZERO) {
                    if let Some(uv_pt) = ignored(trim.evaluate_point(k, this_u))? {
                        let uv = Point2::new(uv_pt.x, uv_pt.y);
                        if domain.contains_point(uv, 0.0) {
                            if let Some(q) =
                                ignored(NetScope::with_net(k, || other.evaluate_point(k, uv)))?
                            {
                                if let Some(upper) = certified_triangle_upper(this_pos, q, bound) {
                                    if upper <= limit {
                                        sample_upper = Some(upper);
                                        guess = Some(uv);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if sample_upper.is_none() {
                let (mut ok, mut uv, mut dist) =
                    NetScope::with_net(k, || surface_drop(k, other, this_pos, &domain, guess))?;
                let try_global = guess.is_some()
                    && (!ok
                        || dist > tol * 100.0
                        || (dist > tol && domain.is_point_on_boundary(uv, EFF_ZERO).0));
                if try_global {
                    (ok, uv, dist) =
                        NetScope::with_net(k, || surface_drop(k, other, this_pos, &domain, None))?;
                }
                let _ = dist;
                if ok && domain.contains_point(uv, 0.0) {
                    if let Some(q) = ignored(NetScope::with_net(k, || other.evaluate_point(k, uv)))?
                    {
                        if let Some(upper) = certified_triangle_upper(this_pos, q, bound) {
                            if upper <= limit {
                                sample_upper = Some(upper);
                                guess = Some(uv);
                            }
                        }
                    }
                }
            }

            let Some(upper) = sample_upper else {
                return Ok(None);
            };
            max_upper = max_upper.max(upper);
        }

        Ok(Some(max_upper))
    }

    /// Not upstream: [`Self::sampled_crv_srf_upper_bound_on_net`] with no net, for any surface: at
    /// each parameter [`Self::crv_srf_gap`] samples, the surface's own point at the edge's trim
    /// curve `uv_trim` there. That point is on the surface, so the sample's gap is at most the
    /// distance to it, and one evaluation a sample shows a gap within `limit` where the drop looks
    /// for the nearest point (on a blend's definition, a station solve for every point it tries).
    /// At a parameter where the build measured the blend's net against its definition the net's
    /// point answers, with no solve ([`StatedBound`]): on a rail cut inside a span, all but the
    /// samples of the cut spans. The largest of those distances; `Ok(None)` as soon as one is over
    /// `limit` or cannot be taken: the caller then measures the gap.
    pub(crate) fn sampled_crv_srf_upper_bound_at_trim(
        &mut self,
        k: &Kernel,
        uv_trim: &Curve,
        limit: f64,
    ) -> Result<Option<f64>> {
        let GapGeometry::CrvSrf { curve, other } = self.geometry else {
            return Ok(None);
        };
        let Some(vals) = ignored(self.sample_normalized_values(k))? else {
            return Ok(None);
        };
        let Some(domain) = ignored(other.natural_uv_domain_with_nurb(k))? else {
            return Ok(None);
        };
        let trimmed = uv_trim.natural_interval();
        let stated = StatedBound::of(k, other);
        let mut max_upper = 0.0_f64;
        for ii in 0..self.sample_cnt_u {
            let t = self.sample_ivl_u.evaluate(at(&vals, ii)?);
            if !trimmed.contains_value(t, EFF_ZERO) {
                return Ok(None);
            }
            let (Some(p), Some(uv)) = (
                ignored(curve.evaluate_point(k, t))?,
                ignored(uv_trim.evaluate_point(k, t))?,
            ) else {
                return Ok(None);
            };
            let uv = Point2::new(uv.x, uv.y);
            if !domain.contains_point(uv, 0.0) {
                return Ok(None);
            }
            match upper_bound_at(k, other, stated.as_ref(), p, uv, limit)? {
                Some(upper) => max_upper = max_upper.max(upper),
                None => return Ok(None),
            }
        }
        Ok(Some(max_upper))
    }
}

/// Not upstream: the bound a blend's net built with "Certify geometry" off states of its distance
/// from the definition, and where on the rails it was measured. The build measured each of the
/// net's spans at its ends and quarters, both rails among the points across
/// (`blend::fillet_section::section`'s sampled spans), and holds the net to twice the most it
/// found. At those points alone the bound is a measurement, the one
/// [`ProceduralBlend::rail_distance`] takes for a rail of whole spans; between them it is an
/// estimate, and nothing is taken from it here.
///
/// [`ProceduralBlend::rail_distance`]: crate::surface::procedural_blend::ProceduralBlend::rail_distance
struct StatedBound {
    /// The net's bound.
    bound: f64,
    /// The net's breakpoints along its stations.
    breaks: Vec<f64>,
    /// The ends of the net's domain across: its rails.
    rails: [f64; 2],
    /// Whether the stations run along `v`.
    swapped: bool,
}

impl StatedBound {
    /// The stated bound of `surface`; `None` for any surface but a blend whose bound is stated,
    /// not proved ([`certified_net_bound`] is for those), and whose definition answers on `k`.
    fn of(k: &Kernel, surface: &Surface) -> Option<Self> {
        let SurfaceKind::ProceduralBlend(pb) = surface.kind() else {
            return None;
        };
        let bound = pb.bound();
        if !pb.is_uncertified() || pb.net_answers(k) || !bound.is_finite() || bound < 0.0 {
            return None;
        }
        let (_, _, swapped) = pb.definition_map();
        let net = pb.net();
        let domain = net.natural_uv_domain();
        let (along, rails) = if swapped {
            (SurfParamType::V, [domain.min().x, domain.max().x])
        } else {
            (SurfParamType::U, [domain.min().y, domain.max().y])
        };
        let (breaks, _) = net.knots(along, None).ok()?;
        Some(Self {
            bound,
            breaks,
            rails,
            swapped,
        })
    }

    /// The point of a rail at which the net was measured that `uv` is, to a millionth of a span;
    /// `None` where `uv` is no such point.
    fn measured_at(&self, uv: Point2) -> Option<Point2> {
        let (s, t) = if self.swapped {
            (uv.y, uv.x)
        } else {
            (uv.x, uv.y)
        };
        let [low, high] = self.rails;
        let near = 1e-12 * (high - low).abs();
        let rail = self.rails.into_iter().find(|&r| (t - r).abs() <= near)?;
        let next = self.breaks.partition_point(|&b| b <= s);
        let last = self.breaks.len().checked_sub(1)?;
        let end = next.min(last);
        let (a, b) = (
            *self.breaks.get(end.checked_sub(1)?)?,
            *self.breaks.get(end)?,
        );
        let quarters = 4.0 * (s - a) / (b - a);
        let quarter = quarters.round();
        if !((quarters - quarter).abs() <= 4e-6 && (0.0..=4.0).contains(&quarter)) {
            return None;
        }
        let s = if quarter == 4.0 {
            b
        } else {
            a + 0.25 * quarter * (b - a)
        };
        Some(if self.swapped {
            Point2::new(rail, s)
        } else {
            Point2::new(s, rail)
        })
    }
}

/// Not upstream: the distance from `point` to `surface`'s own point at `uv`, rounded up, where it
/// is within `limit`: a bound of `point`'s gap to the surface. Where the build measured the
/// surface's net at `uv` (`stated`) and the net's point there with the bound is within `limit`,
/// that is taken, with no solve; elsewhere the definition is evaluated.
///
/// # Errors
///
/// The unported and cancelled errors of the evaluations.
fn upper_bound_at(
    k: &Kernel,
    surface: &Surface,
    stated: Option<&StatedBound>,
    point: Point3,
    uv: Point2,
    limit: f64,
) -> Result<Option<f64>> {
    if let Some((stated, at)) = stated.and_then(|s| Some((s, s.measured_at(uv)?))) {
        if let Some(q) = ignored(NetScope::with_net(k, || surface.evaluate_point(k, at)))? {
            let upper = certified_triangle_upper(point, q, stated.bound);
            if upper.is_some_and(|upper| upper <= limit) {
                return Ok(upper);
            }
        }
    }
    let Some(q) = ignored(surface.evaluate_point(k, uv))? else {
        return Ok(None);
    };
    Ok(certified_triangle_upper(point, q, 0.0).filter(|&upper| upper <= limit))
}

/// Not upstream: [`certified_pt_srf_upper_bound`] of a blend with no proved net: the gap of
/// `point` bounded by the blend's own point at the one of `witnesses` (points of its parameters)
/// whose net point is nearest, one solve at most ([`upper_bound_at`]) where the drop solves for
/// every point it tries. `Ok(None)` where that is not within `limit`, or for any other surface.
///
/// # Errors
///
/// The unported and cancelled errors of the evaluations.
pub(crate) fn blend_pt_upper_bound(
    k: &Kernel,
    surface: &Surface,
    point: Point3,
    witnesses: &[Point2],
    limit: f64,
) -> Result<Option<f64>> {
    if !matches!(surface.kind(), SurfaceKind::ProceduralBlend(_)) {
        return Ok(None);
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let mut nearest: Option<(f64, Point2)> = None;
    for &uv in witnesses {
        if !(uv.x.is_finite() && uv.y.is_finite() && domain.contains_point(uv, 0.0)) {
            continue;
        }
        if let Some(q) = ignored(NetScope::with_net(k, || surface.evaluate_point(k, uv)))? {
            let d = point.distance(q);
            if nearest.is_none_or(|(least, _)| d < least) {
                nearest = Some((d, uv));
            }
        }
    }
    let Some((_, uv)) = nearest else {
        return Ok(None);
    };
    let stated = StatedBound::of(k, surface);
    upper_bound_at(k, surface, stated.as_ref(), point, uv, limit)
}

/// For a procedural surface whose exact definition `S` is proved to stay within a finite
/// uniform bound `B` of its B-spline net `N` (`|S(u, v) - N(u, v)| <= B` over the domain)
/// and whose evaluations on `k` currently use `S` rather than `N`, returns `Some(B)`.
///
/// Uncertified blends (`ProceduralBlend::is_uncertified`, whose stored bound is only a
/// sampled estimate) return `None` so callers fall through to exact `S`.
pub(crate) fn certified_net_bound(k: &Kernel, surface: &Surface) -> Option<f64> {
    if let SurfaceKind::ProceduralBlend(pb) = surface.kind() {
        let b = pb.bound();
        if !pb.is_uncertified() && !pb.net_answers(k) && b.is_finite() && b >= 0.0 {
            return Some(b);
        }
    }
    if let Some(sweep) = surface.procedural_sweep() {
        let b = sweep.bound();
        if !sweep.sweep.net_answers(k) && b.is_finite() && b >= 0.0 {
            return Some(b);
        }
    }
    None
}

/// Outward-rounded upper bound on `|a - b| + bound` using [`crate::geom::certified::distance`],
/// `nurbs::math::gamma`, and `next_up`, so every rounding step moves outward in the object's
/// own frame (`docs/definitions-and-certificates.md` §7).
pub(crate) fn certified_triangle_upper(a: Point3, b: Point3, bound: f64) -> Option<f64> {
    use crate::geom::certified::{distance, gamma, next_up, UNDERFLOW_ROOT};
    if !(a.x.is_finite()
        && a.y.is_finite()
        && a.z.is_finite()
        && b.x.is_finite()
        && b.y.is_finite()
        && b.z.is_finite()
        && bound.is_finite()
        && bound >= 0.0)
    {
        return None;
    }
    let d = distance(a, b);
    // `gamma(6)` encloses `distance`'s `gamma(5)` plus the rounding of `gamma` itself.
    let d_err = next_up(next_up(gamma(6) * d.value) + UNDERFLOW_ROOT);
    let d_hi = next_up(d.value + d_err);
    let upper = next_up(d_hi + bound);
    upper.is_finite().then_some(upper)
}

/// Certified-net upper bound for a point-to-surface gap against `limit` (not upstream):
/// checks candidate in-domain UV `witnesses` on `surface`'s certified B-spline net `N` first,
/// then falls back to dropping `point` on `N`. Returns `Ok(Some(upper))` only when the
/// outward-rounded triangle bound `|point - N(uv)| + bound <= limit`, proving
/// `min |point - S| <= limit`.
pub(crate) fn certified_pt_srf_upper_bound(
    k: &Kernel,
    surface: &Surface,
    point: Point3,
    witnesses: &[Point2],
    bound: f64,
    limit: f64,
) -> Result<Option<f64>> {
    if !(bound.is_finite()
        && bound >= 0.0
        && limit.is_finite()
        && bound <= limit
        && point.x.is_finite()
        && point.y.is_finite()
        && point.z.is_finite())
    {
        return Ok(None);
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for &uv in witnesses {
        if uv.x.is_finite() && uv.y.is_finite() && domain.contains_point(uv, 0.0) {
            if let Some(q) = ignored(NetScope::with_net(k, || surface.evaluate_point(k, uv)))? {
                if let Some(upper) = certified_triangle_upper(point, q, bound) {
                    if upper <= limit {
                        return Ok(Some(upper));
                    }
                }
            }
        }
    }
    let (ok, uv, _) = NetScope::with_net(k, || surface_drop(k, surface, point, &domain, None))?;
    if ok && domain.contains_point(uv, 0.0) {
        if let Some(q) = ignored(NetScope::with_net(k, || surface.evaluate_point(k, uv)))? {
            if let Some(upper) = certified_triangle_upper(point, q, bound) {
                if upper <= limit {
                    return Ok(Some(upper));
                }
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::Line;
    use crate::math::det;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    use crate::surface::curve_bounded_surface::CurveBoundedSurface;

    // A piecewise linear gap with a peak of 10 at t=15, on [10,16].
    fn wr89_curve() -> Curve {
        let points: Vec<_> = [0.0, 0.0, 0.0, 0.0, 0.0, 10.0, 0.0]
            .into_iter()
            .map(|z| CPoint::from_point(Vec3::new(0.0, 0.0, z)))
            .collect();
        Curve::from(
            BSplineCurve::from_data(
                3,
                6,
                8,
                1,
                &points,
                &[10.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 16.0],
            )
            .unwrap(),
        )
    }

    fn assert_wr89_params(f: &GapFunction<'_>, us: &[f64], vs: &[f64]) {
        assert_eq!((f.sample_cnt_u(), f.sample_cnt_v()), (us.len(), vs.len()));
        let expected = vs.iter().flat_map(|&v| us.iter().map(move |&u| (u, v)));
        assert_eq!(f.samples().len(), us.len() * vs.len());
        for (sample, (u, v)) in f.samples().iter().zip(expected) {
            assert!((sample.this_param.x - u).abs() < 1e-12, "{sample:?} u={u}");
            assert!((sample.this_param.y - v).abs() < 1e-12, "{sample:?} v={v}");
        }
    }

    #[test]
    fn wr89_trimmed_curve_finds_the_missed_gap_peak() {
        let curve = wr89_curve();
        let interval = Extent1d::from_raw(14.0, 16.0);
        let k = Kernel::default();
        let mut fixed = GapFunction::crv_pt(1.0, &curve, &interval, Vec3::ZERO, 3);
        let max = *fixed.max_gap_sample(&k, false).unwrap();
        assert_eq!(max.this_param.x, 15.0);
        assert_eq!(max.length(), 10.0);
        assert_wr89_params(&fixed, &[14.0, 14.5, 15.0, 15.5, 16.0], &[0.0]);
        let lengths: Vec<_> = fixed.samples().iter().map(GapSample::length).collect();
        assert_eq!(lengths, [0.0, 5.0, 10.0, 5.0, 0.0]);
        assert_eq!(fixed.samples_state(), SamplesState::Set);
        assert_eq!(fixed.all_normal_gaps(), Some(true));

        let mut stop = GapFunction::crv_pt(1.0, &curve, &interval, Vec3::ZERO, 3);
        let first_big = *stop.max_gap_sample(&k, true).unwrap();
        assert_eq!(first_big.this_param.x, 14.5);
        assert_eq!(first_big.length(), 5.0);
        assert_eq!(stop.samples_state(), SamplesState::UntilBigGap);
    }

    /// Not upstream: a curve/surface gap to a procedural blend is its definition's, each drop
    /// searched on the blend's net and solved on the definition from there ([`blend_drop`]). The round is the cylinder of
    /// radius 2 about (x, 2, 2) between y = 0 and z = 0, so a point 2 + g from that axis
    /// along (0, -1, -1) is g from it, its foot the middle of the arc.
    #[test]
    fn a_gap_to_a_procedural_blend_is_its_definitions_from_the_nets_foot() {
        use crate::surface::procedural_blend::BlendCounts;
        let (k, pb) = crate::surface::extend::test_support::round_blend(1, true);
        let round = Surface::from(pb);
        let at = |x: f64, g: f64| {
            let d = (2.0 + g) / det::sqrt(2.0);
            Point3::new(x, 2.0 - d, 2.0 - d)
        };
        // 1e-4 from the round at x = 1, 3e-4 at x = 9, in between linear in x
        let curve = Curve::from(
            BSplineCurve::create_line_segment(3, at(1.0, 1e-4), at(9.0, 3e-4)).unwrap(),
        );
        let ivl = curve.natural_interval();
        k.blend_counts.set(BlendCounts::default());
        let mut f = GapFunction::crv_srf(1e-3, &curve, &ivl, &round, 20);
        let max = *f.max_gap_sample(&k, false).unwrap();
        assert!((max.length() - 3e-4).abs() < 1e-10, "{max:?}");
        assert_eq!(max.this_param.x, ivl.max());
        assert_eq!(max.drop_type(), GapDropType::Normal);
        for sample in f.samples() {
            let x = curve.evaluate_point(&k, sample.this_param.x).unwrap().x;
            let g = 1e-4 + 2e-4 * (x - 1.0) / 8.0;
            assert!((sample.length() - g).abs() < 1e-10, "{sample:?}: {g}");
        }
        // the net placed the drops' starts; the definition answered them
        let counts = k.blend_counts.get();
        assert!(counts.net_evaluations > 0, "{counts:?}");
        assert!(counts.solves > 0, "{counts:?}");
        // a single drop takes the net's path, not upstream's: its foot is the middle of the
        // arc at x = 5, (5, 2 - sqrt 2, 2 - sqrt 2), 2e-4 from the point 2.0002 from the axis
        let domain = round.natural_uv_domain_with_nurb(&k).unwrap();
        let (found, uv, dist) = blend_drop(&k, &round, at(5.0, 2e-4), &domain, None)
            .unwrap()
            .unwrap();
        assert!(found);
        assert!((dist - 2e-4).abs() < 1e-10, "{dist}");
        let foot = round.evaluate_point(&k, uv).unwrap();
        let mid = Point3::new(5.0, 2.0 - det::sqrt(2.0), 2.0 - det::sqrt(2.0));
        assert!(foot.distance(mid) < 1e-9, "{foot:?}");
        // inside a scope its net answers, the drop is upstream's
        let _net = NetScope::new(&k);
        assert!(blend_drop(&k, &round, at(5.0, 2e-4), &domain, None)
            .unwrap()
            .is_none());
    }

    /// Not upstream: the gaps of the curve above, bounded by the round's own points at its trim
    /// ([`GapFunction::sampled_crv_srf_upper_bound_at_trim`]) with fewer solves than the drops
    /// take; a trim a thousandth off the feet bounds nothing within the limit.
    #[test]
    fn a_gap_is_bounded_by_the_surface_at_the_trim() {
        use crate::surface::procedural_blend::BlendCounts;
        let (k, pb) = crate::surface::extend::test_support::round_blend(1, true);
        let round = Surface::from(pb);
        let domain = round.natural_uv_domain_with_nurb(&k).unwrap();
        let at = |x: f64, g: f64| {
            let d = (2.0 + g) / det::sqrt(2.0);
            Point3::new(x, 2.0 - d, 2.0 - d)
        };
        let ends = [at(1.0, 1e-4), at(9.0, 3e-4)];
        let feet = ends.map(|p| {
            let (_, uv, _) = blend_drop(&k, &round, p, &domain, None).unwrap().unwrap();
            uv
        });
        let line = |dim: u64, [a, z]: [Point3; 2]| {
            Curve::from(BSplineCurve::create_line_segment(dim, a, z).unwrap())
        };
        let trim = |off: f64| line(2, feet.map(|uv| Point3::new(uv.x + off, uv.y + off, 0.0)));
        let curve = line(3, ends);
        let mut f = GapFunction::crv_srf(1e-3, &curve, &curve.natural_interval(), &round, 20);
        k.blend_counts.set(BlendCounts::default());
        let bound = f
            .sampled_crv_srf_upper_bound_at_trim(&k, &trim(0.0), 4e-4)
            .unwrap()
            .unwrap();
        let solves = k.blend_counts.get().solves;
        assert!((bound - 3e-4).abs() < 1e-9, "{bound}");
        let off = f.sampled_crv_srf_upper_bound_at_trim(&k, &trim(1e-3), 4e-4);
        assert_eq!(off.unwrap(), None);
        k.blend_counts.set(BlendCounts::default());
        f.max_gap_sample(&k, false).unwrap();
        let dropped = k.blend_counts.get().solves;
        assert!(solves < dropped, "{solves} of {dropped}");
    }

    /// Not upstream: on a rail of a round whose bound is stated ("Certify geometry" off) the
    /// samples at the ends and quarters of the net's spans take the net's points, and only the
    /// others are solved; the bound is the one of a round solved at every sample. A corner of the
    /// round takes no solve. Between the rails, and off the quarters, nothing is taken.
    #[test]
    fn a_rail_is_solved_only_where_its_net_was_not_measured() {
        use crate::blend::fillet_section::definition::StationMemo;
        use crate::surface::procedural_blend::BlendCounts;
        let (k, pb) = crate::surface::extend::test_support::round_blend(1, true);
        assert!(!pb.definition_map().2);
        let mut stated = pb.clone();
        stated.mark_uncertified();
        let (proved, stated) = (Surface::from(pb), Surface::from(stated));
        let domain = proved.natural_uv_domain_with_nurb(&k).unwrap();
        let (low, high) = (domain.min(), domain.max());
        let fresh = || {
            *k.blend_station_memo.borrow_mut() = StationMemo::default();
            k.blend_counts.set(BlendCounts::default());
        };
        let ends = [low, Point2::new(high.x, low.y)];
        let feet = ends.map(|uv| proved.evaluate_point(&k, uv).unwrap());
        let line = |dim: u64, [a, z]: [Point3; 2]| {
            Curve::from(BSplineCurve::create_line_segment(dim, a, z).unwrap())
        };
        let trim = line(2, ends.map(|uv| Point3::new(uv.x, uv.y, 0.0)));
        let rail = line(3, feet);
        let bounded = |round: &Surface| {
            fresh();
            let ivl = rail.natural_interval();
            let mut f = GapFunction::crv_srf(1e-3, &rail, &ivl, round, 20);
            let upper = f.sampled_crv_srf_upper_bound_at_trim(&k, &trim, 1e-6);
            (upper.unwrap().unwrap(), k.blend_counts.get().solves)
        };
        let ((every, all), (some, few)) = (bounded(&proved), bounded(&stated));
        assert!(every < 1e-8 && some < 1e-8, "{every} {some}");
        assert!(few < all, "{few} of {all}");

        fresh();
        let corner = blend_pt_upper_bound(&k, &stated, feet[1], &ends, 1e-6).unwrap();
        assert!(corner.is_some_and(|gap| gap < 1e-8), "{corner:?}");
        assert_eq!(k.blend_counts.get().solves, 0);

        let measured = StatedBound::of(&k, &stated).unwrap();
        assert!(StatedBound::of(&k, &proved).is_none());
        let (a, b) = (measured.breaks[0], measured.breaks[1]);
        let at = |x: f64, y: f64| measured.measured_at(Point2::new(a + x * (b - a), y));
        assert_eq!(
            at(0.75, high.y),
            Some(Point2::new(a + 0.75 * (b - a), high.y))
        );
        assert_eq!(at(0.7, high.y), None);
        assert_eq!(at(0.75, 0.5 * (low.y + high.y)), None);
    }

    #[test]
    fn wr89_curve_surface_gap_finds_the_peak_with_the_edge_face_sample_count() {
        let curve = wr89_curve();
        let plane = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 1.0),
        ));
        let interval = Extent1d::from_raw(14.0, 16.0);
        let k = Kernel::default();
        // CalcMaxEdgeFaceGap uses this gap function with 20 requested samples.
        let mut f = GapFunction::crv_srf(1.0, &curve, &interval, &plane, 20);
        let max = *f.max_gap_sample(&k, false).unwrap();
        assert!((max.length() - 10.0).abs() < 1e-12);
        assert_eq!(max.drop_type(), GapDropType::Normal);
        assert!((max.this_param.x - 15.0).abs() < 1e-12);
        assert_eq!(max.other_pos, Vec3::ZERO);
    }

    #[test]
    fn wr89_curve_samples_include_trim_ends_and_span_centers() {
        let curve = wr89_curve();
        let k = Kernel::default();
        for (interval, count, expected) in [
            ((14.25, 15.75), 3, vec![14.25, 14.625, 15.0, 15.375, 15.75]),
            ((14.0, 15.0), 1, vec![14.0, 14.5, 15.0]),
            (
                (14.0, 16.0),
                8,
                vec![14.0, 14.25, 14.5, 14.75, 15.0, 15.25, 15.5, 15.75, 16.0],
            ),
            ((10.0, 12.0), 3, vec![10.0, 10.5, 11.0, 11.5, 12.0]),
            (
                (14.0 + 1e-10, 16.0 - 1e-10),
                3,
                vec![14.0 + 1e-10, 14.5 + 5e-11, 15.0, 15.5 - 5e-11, 16.0 - 1e-10],
            ),
        ] {
            let interval = Extent1d::from_raw(interval.0, interval.1);
            let mut f = GapFunction::crv_pt(1.0, &curve, &interval, Vec3::ZERO, count);
            f.build_sample_set(&k, false).unwrap();
            assert_wr89_params(&f, &expected, &[0.0]);
            assert_eq!(f.samples().first().unwrap().this_param.x, interval.min());
            assert_eq!(f.samples().last().unwrap().this_param.x, interval.max());
        }
    }

    #[test]
    fn wr89_surface_grid_uses_both_trimmed_knot_ranges() {
        let points: Vec<Vec<_>> = [10.0, 11.0, 13.0, 16.0]
            .into_iter()
            .map(|u| {
                [-4.0, -2.0, 1.0, 2.0]
                    .into_iter()
                    .map(|v| CPoint::from_point(Vec3::new(u, v, 2.0)))
                    .collect()
            })
            .collect();
        let surface = Surface::from(
            BSplineSurface::from_data(
                3,
                3,
                1,
                1,
                5,
                5,
                &points,
                &[10.0, 10.0, 11.0, 13.0, 16.0, 16.0],
                &[-4.0, -4.0, -2.0, 1.0, 2.0, 2.0],
            )
            .unwrap(),
        );
        let domain = Extent2d::from_bounds(11.5, -3.0, 15.0, 1.5);
        let k = Kernel::default();
        let mut f = GapFunction::srf_pt(1.0, &surface, &domain, Vec3::ZERO, 3);
        f.set_sample_cnt(3, 3);
        f.build_sample_set(&k, false).unwrap();
        assert_wr89_params(
            &f,
            &[11.5, 12.25, 13.0, 14.0, 15.0],
            &[-3.0, -2.5, -2.0, -0.5, 1.0, 1.25, 1.5],
        );
        for sample in f.samples() {
            let expected = (sample.this_param.x * sample.this_param.x
                + sample.this_param.y * sample.this_param.y
                + 4.0)
                .sqrt();
            assert!((sample.length() - expected).abs() < 1e-12);
        }
    }

    #[test]
    fn collapsed_gap_domains_sample_curves_and_surfaces_once() {
        let k = Kernel::default();
        let curve = wr89_curve();
        let line = Curve::from(Line::from_points(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), 3));
        for (curve, u, gap) in [(&curve, 14.0, 0.0), (&curve, 14.5, 5.0), (&line, 0.5, 0.5)] {
            for width in [0.0, eff_zero_param() / 2.0] {
                let interval = Extent1d::from_raw(u, u + width);
                let mut f = GapFunction::crv_pt(1.0, curve, &interval, Vec3::ZERO, 3);
                f.build_sample_set(&k, false).unwrap();
                assert_wr89_params(&f, &[u], &[0.0]);
                assert_eq!(f.samples()[0].length(), gap);
            }
        }

        let spline = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 2.0),
                Vec3::new(1.0, 0.0, 2.0),
                Vec3::new(0.0, 1.0, 2.0),
                Vec3::new(1.0, 1.0, 2.0),
            )
            .unwrap(),
        );
        let bounded = Surface::from(
            CurveBoundedSurface::new(spline.clone(), Vec::new(), Vec::new(), true).unwrap(),
        );
        let plane = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::Z,
        ));
        for surface in [&spline, &bounded, &plane] {
            for width in [0.0, eff_zero_param() / 2.0] {
                for (domain, us, vs) in [
                    (
                        Extent2d::from_bounds(0.5, 0.0, 0.5 + width, 1.0),
                        vec![0.5],
                        vec![0.0, 0.5, 1.0],
                    ),
                    (
                        Extent2d::from_bounds(0.0, 0.5, 1.0, 0.5 + width),
                        vec![0.0, 0.5, 1.0],
                        vec![0.5],
                    ),
                    (
                        Extent2d::from_bounds(0.5, 0.5, 0.5 + width, 0.5 + width),
                        vec![0.5],
                        vec![0.5],
                    ),
                ] {
                    let mut f = GapFunction::srf_pt(1.0, surface, &domain, Vec3::ZERO, 3);
                    f.set_sample_cnt(3, 3);
                    f.build_sample_set(&k, false).unwrap();
                    assert_wr89_params(&f, &us, &vs);
                    for sample in f.samples() {
                        let uv = sample.this_param;
                        assert!(
                            (sample.length() - (uv.x * uv.x + uv.y * uv.y + 4.0).sqrt()).abs()
                                < 1e-12
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_narrow_gap_interval_keeps_the_knot_between_its_ends() {
        let curve = wr89_curve();
        let tol = eff_zero_param();
        let interval = Extent1d::from_raw(15.0 - 0.8 * tol, 15.0 + 0.4 * tol);
        let mut f = GapFunction::crv_pt(1.0, &curve, &interval, Vec3::ZERO, 3);
        f.build_sample_set(&Kernel::default(), false).unwrap();
        assert_wr89_params(
            &f,
            &[
                interval.min(),
                (interval.min() + 15.0) / 2.0,
                15.0,
                (15.0 + interval.max()) / 2.0,
                interval.max(),
            ],
            &[0.0],
        );
        assert_eq!(
            f.max_gap_sample(&Kernel::default(), false)
                .unwrap()
                .length(),
            10.0
        );
    }

    #[test]
    fn a_narrow_gap_interval_keeps_every_interior_knot() {
        let tol = eff_zero_param();
        let peak = 15.0 + 0.1 * tol;
        let points: Vec<_> = [0.0, 0.0, 10.0, 0.0]
            .into_iter()
            .map(|z| CPoint::from_point(Vec3::new(0.0, 0.0, z)))
            .collect();
        let curve = Curve::from(
            BSplineCurve::from_data(3, 3, 5, 1, &points, &[14.0, 14.0, 15.0, peak, 16.0, 16.0])
                .unwrap(),
        );
        let interval = Extent1d::from_raw(15.0 - 0.8 * tol, 15.0 + 0.4 * tol);
        let mut f = GapFunction::crv_pt(1.0, &curve, &interval, Vec3::ZERO, 3);
        f.build_sample_set(&Kernel::default(), false).unwrap();
        assert_wr89_params(
            &f,
            &[
                interval.min(),
                (interval.min() + 15.0) / 2.0,
                15.0,
                (15.0 + peak) / 2.0,
                peak,
                (peak + interval.max()) / 2.0,
                interval.max(),
            ],
            &[0.0],
        );
        assert_eq!(
            f.max_gap_sample(&Kernel::default(), false)
                .unwrap()
                .length(),
            10.0
        );
    }

    #[test]
    fn an_iso_line_keeps_the_gap_peak_at_a_knot() {
        // S(u,v) = (u, v, z(v)); z has its unique peak of 10 at the crease v=1/4.
        let points: Vec<Vec<_>> = [0.0, 1.0]
            .into_iter()
            .map(|u| {
                [(0.0, 0.0), (0.25, 10.0), (1.0, 0.0)]
                    .into_iter()
                    .map(|(v, z)| CPoint::from_point(Vec3::new(u, v, z)))
                    .collect()
            })
            .collect();
        let surface = Surface::from(
            BSplineSurface::from_data(
                1,
                2,
                1,
                1,
                3,
                4,
                &points,
                &[0.0, 0.0, 1.0, 1.0],
                &[0.0, 0.0, 0.25, 1.0, 1.0],
            )
            .unwrap(),
        );
        let domain = Extent2d::from_bounds(0.5, 0.0, 0.5, 1.0);
        let plane = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::Z,
        ));
        let mut f = GapFunction::srf_srf(1.0, &surface, &domain, &plane, 3, 3);
        f.build_sample_set(&Kernel::default(), false).unwrap();
        assert_wr89_params(&f, &[0.5], &[0.0, 0.125, 0.25, 0.625, 1.0]);
        assert!(
            (f.max_gap_sample(&Kernel::default(), false)
                .unwrap()
                .length()
                - 10.0)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn invalid_gap_domains_are_refused_for_every_geometry_kind() {
        let k = Kernel::default();
        let spline = wr89_curve();
        let line = Curve::from(Line::from_points(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), 3));
        let surface = wr88_non_bspline_surface(0.0);
        for interval in [
            Extent1d::new(),
            Extent1d::from_raw(1.0, 0.0),
            Extent1d::from_raw(f64::NAN, 1.0),
            Extent1d::from_raw(0.0, f64::INFINITY),
            Extent1d::from_raw(-f64::MAX, f64::MAX),
        ] {
            for curve in [&spline, &line] {
                let mut f = GapFunction::crv_pt(1.0, curve, &interval, Vec3::ZERO, 3);
                assert!(f.build_sample_set(&k, false).is_err(), "{interval:?}");
            }
            for use_v in [false, true] {
                let mut domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
                if use_v {
                    domain.set_v_interval(&interval);
                } else {
                    domain.set_u_interval(&interval);
                }
                let mut f = GapFunction::srf_pt(1.0, &surface, &domain, Vec3::ZERO, 3);
                assert!(f.build_sample_set(&k, false).is_err(), "{domain:?}");
            }
        }
    }

    #[test]
    fn wr89_unsupported_inputs_are_errors() {
        let curve = wr89_curve();
        let k = Kernel::default();
        let interval = curve.natural_interval();
        for (interval, count) in [(interval, 0), (interval, usize::MAX)] {
            let mut f = GapFunction::crv_pt(1.0, &curve, &interval, Vec3::ZERO, count);
            assert!(f.build_sample_set(&k, false).is_err());
        }
    }

    /// Creates a non-B-spline `CurveBoundedSurface` with bilinear basis.
    /// The basis surface interpolates `(0,0,0)` -> `(1,0,0)` -> `(0,1,z_max)` -> `(1,1,z_max)`.
    /// Natural domain is `[0, 1] x [0, 1]`, and `z(u, v) = z_max * v`.
    fn wr88_non_bspline_surface(z_max: f64) -> Surface {
        let basis = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, z_max),
                Point3::new(1.0, 1.0, z_max),
            )
            .unwrap(),
        );
        Surface::from(CurveBoundedSurface::new(basis, Vec::new(), Vec::new(), true).unwrap())
    }

    /// Asserts that all samples in `f` match the Cartesian product of `us` and `vs` in row-major order.
    fn assert_wr88_params(f: &GapFunction<'_>, us: &[f64], vs: &[f64]) {
        assert_eq!((f.sample_cnt_u(), f.sample_cnt_v()), (us.len(), vs.len()));
        let expected = vs.iter().flat_map(|&v| us.iter().map(move |&u| (u, v)));
        assert_eq!(f.samples().len(), us.len() * vs.len());
        for (sample, (u, v)) in f.samples().iter().zip(expected) {
            assert!(
                (sample.this_param.x - u).abs() < 1e-12,
                "u mismatch: sample={sample:?} expected_u={u}"
            );
            assert!(
                (sample.this_param.y - v).abs() < 1e-12,
                "v mismatch: sample={sample:?} expected_v={v}"
            );
        }
    }

    #[test]
    fn wr88_non_bspline_surface_v_stride_normalizes_within_unit_domain() {
        let surface = wr88_non_bspline_surface(0.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let k = Kernel::default();

        // Case A: cu = 5, cv = 4 -> V stride is (jj - cu) / (cv - 1) = 1/3, 2/3
        let mut f1 = GapFunction::srf_pt(1.0, &surface, &domain, Point3::ZERO, 5);
        f1.set_sample_cnt(5, 4);
        f1.build_sample_set(&k, false).unwrap();
        let expected_us1 = [0.0, 0.25, 0.5, 0.75, 1.0];
        let expected_vs1 = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        assert_wr88_params(&f1, &expected_us1, &expected_vs1);
        for sample in f1.samples() {
            assert!((0.0..=1.0).contains(&sample.this_param.y));
        }

        // Case B: cu = 3, cv = 3 -> V stride is (4 - 3) / 2 = 0.5
        let mut f2 = GapFunction::srf_pt(1.0, &surface, &domain, Point3::ZERO, 3);
        f2.set_sample_cnt(3, 3);
        f2.build_sample_set(&k, false).unwrap();
        let expected_us2 = [0.0, 0.5, 1.0];
        let expected_vs2 = [0.0, 0.5, 1.0];
        assert_wr88_params(&f2, &expected_us2, &expected_vs2);
        for sample in f2.samples() {
            assert!((0.0..=1.0).contains(&sample.this_param.y));
        }
    }

    #[test]
    fn wr88_boundary_conditions_cv_counts_and_cu_independence() {
        let surface = wr88_non_bspline_surface(0.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);

        let k = Kernel::default();

        // Boundary 1: cv = 1 (default from srf_pt, no V stride)
        let mut f = GapFunction::srf_pt(1.0, &surface, &domain, Point3::ZERO, 4);
        f.build_sample_set(&k, false).unwrap();
        assert_wr88_params(&f, &[0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0], &[0.0]);

        // Boundary 2: cv = 2 (endpoints only; internal loop does not execute)
        let mut f = GapFunction::srf_pt(1.0, &surface, &domain, Point3::ZERO, 3);
        f.set_sample_cnt(3, 2);
        f.build_sample_set(&k, false).unwrap();
        assert_wr88_params(&f, &[0.0, 0.5, 1.0], &[0.0, 1.0]);

        // Independence of cu: with cv = 4 and cu = 2, 4, 10, the V values are always
        // [0.0, 1/3, 2/3, 1.0].

        for cu in [2, 4, 10] {
            let mut f_opt = GapFunction::srf_pt(1.0, &surface, &domain, Point3::ZERO, cu);
            f_opt.set_sample_cnt(cu, 4);
            f_opt.build_sample_set(&k, false).unwrap();
            let opt_vs: Vec<f64> = (0..4)
                .map(|jj| f_opt.samples()[jj * cu].this_param.y)
                .collect();
            assert_eq!(opt_vs.len(), 4);
            assert!((opt_vs[0] - 0.0).abs() < 1e-12);
            assert!((opt_vs[1] - 1.0 / 3.0).abs() < 1e-12);
            assert!((opt_vs[2] - 2.0 / 3.0).abs() < 1e-12);
            assert!((opt_vs[3] - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn wr88_non_unit_domain_and_gap_evaluation() {
        // Bilinear patch where z = 10 * v over [0, 1] x [0, 1].
        // Gap evaluated to origin Point3::ZERO.
        let surface = wr88_non_bspline_surface(10.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);

        // With cu = 5, cv = 3 the interior V is (jj - cu) / (cv - 1) = (6 - 5) / 2 = 0.5.
        // The maximum gap occurs on the boundary at v = 1.0, u = 1.0:
        // Point is (1.0, 1.0, 10.0), length = sqrt(1 + 1 + 100) = sqrt(102) ~ 10.0995.
        let k_opt = Kernel::default();
        let mut f_opt = GapFunction::srf_pt(1.0, &surface, &domain, Point3::ZERO, 5);
        f_opt.set_sample_cnt(5, 3);
        let max_opt = *f_opt.max_gap_sample(&k_opt, false).unwrap();
        assert_eq!(max_opt.this_param.y, 1.0);
        assert!((max_opt.this_pos.z - 10.0).abs() < 1e-12);
        assert!((max_opt.length() - (102.0_f64).sqrt()).abs() < 1e-12);

        // Verify all sample positions have z in [0.0, 10.0]
        for sample in f_opt.samples() {
            assert!((0.0..=10.0).contains(&sample.this_pos.z));
            assert!((0.0..=1.0).contains(&sample.this_param.y));
        }
    }

    #[test]
    fn reset_states() {
        let mut g = EdgeFaceGap::new();
        assert!(!g.is_init());
        g.set_edgeuse(Some(EdgeuseId::from_index(3)));
        g.gap_3d = 1.0;
        assert!(g.is_init());
        g.reset();
        assert_eq!(g, EdgeFaceGap::default());

        let mut e = EdgeEdgeGap::new();
        e.edgeuse0 = Some(EdgeuseId::from_index(0));
        assert!(!e.is_init());
        e.set_edgeuse(Some(EdgeuseId::from_index(1)), 1);
        assert!(e.is_init());
        e.reset();
        assert!(!e.is_init());

        let mut v = VertexFaceGap::new();
        v.vertexuse = Some(VertexuseId::from_index(2));
        assert!(v.is_init());
        v.reset();
        assert_eq!(v, VertexFaceGap::default());

        let mut ve = VertexEdgeGap::new();
        ve.vertexuse = Some(VertexuseId::from_index(1));
        ve.edge_t = 0.5;
        assert!(ve.is_init());
        ve.reset();
        assert_eq!(ve, VertexEdgeGap::default());
    }

    #[test]
    fn ordered_index() {
        let mut a = Vec::new();
        assert_eq!(add_unique_get_ordered_index(&mut a, 1.0), 0);
        assert_eq!(add_unique_get_ordered_index(&mut a, 0.0), 0);
        assert_eq!(add_unique_get_ordered_index(&mut a, 3.0), 2);
        assert_eq!(add_unique_get_ordered_index(&mut a, 2.0), 2);
        assert_eq!(add_unique_get_ordered_index(&mut a, 2.0 + 1e-9), 2);
        assert_eq!(add_unique_get_ordered_index(&mut a, 3.0 - 1e-9), 3);
        assert_eq!(a, vec![0.0, 1.0, 2.0, 3.0]);
        assert_eq!(add_unique_get_ordered_index(&mut a, f64::NAN), 0);
    }

    #[test]
    fn tol_point() {
        let mut s = GapSample::default();
        s.set_canonical(
            Vec3::ZERO,
            0.0,
            0.0,
            Vec3::new(1.0, 0.0, 0.0),
            0.0,
            0.0,
            GapDropType::Normal,
            0.25,
        );
        assert!(!s.is_in_tol());
        assert!((s.tol_point().x - 0.25).abs() < 1e-15);
        assert_eq!(s.length(), 1.0);
        s.set_canonical(
            Vec3::ZERO,
            0.0,
            0.0,
            Vec3::ZERO,
            0.0,
            0.0,
            GapDropType::Normal,
            0.0,
        );
        assert!(s.is_in_tol());
        assert_eq!(s.xsect_tol_3d(), XSECT_TOL_3D);
        assert!(!s.tol_point().is_initialized());
    }

    #[test]
    fn gap_array_tracks_longest_added() {
        let g = |l: f64| {
            Gap::from(VertexEdgeGap {
                gap_3d: l,
                ..VertexEdgeGap::new()
            })
        };
        let mut a = GapArray::new();
        assert_eq!(a.max_gap_length(), 0.0);
        a.add(g(1.0));
        a.add(g(3.0));
        a.add(g(2.0));
        assert_eq!(a.max_gap_index(), Some(1));
        let mut b = GapArray::new();
        b.add(g(0.5));
        b.append(&a);
        assert_eq!(b.len(), 4);
        assert_eq!(b.max_gap_index(), Some(2));
        b.reset();
        assert!(b.is_empty());
        assert!(g(1.0).is_less(&g(2.0)));
        let mut x = g(1.0);
        x.assign(&Gap::from(EdgeFaceGap::new()));
        assert_eq!(x.length(), -UNDEF_DOUBLE);
        assert!(x.is_kind_of(types::GAP) && x.is_kind_of(types::VERTEX_EDGE_GAP));
    }

    #[test]
    fn curve_point_samples() {
        let k = Kernel::default();
        let line = Curve::from(Line::from_points(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), 3));
        let ivl = line.natural_interval();
        let mut f = GapFunction::crv_pt(1e-3, &line, &ivl, Vec3::new(0.0, 1.0, 0.0), 5);
        let max = *f.max_gap_sample(&k, false).unwrap();
        assert_eq!(f.samples_state(), SamplesState::Set);
        assert!(f.samples().len() >= 5);
        assert!(max.length() >= 1.0);
        assert_eq!(f.all_normal_gaps(), Some(true));
    }

    #[test]
    fn vertex_edge_gap_on_a_wire() {
        let mut b = Brep::new();
        let v0 = b.add_vertex(Vec3::new(0.0, 0.0, 1e-3)).unwrap();
        let v1 = b.add_vertex(Vec3::new(1.0, 0.0, 0.0)).unwrap();
        let e = b.add_edge(v0, v1).unwrap();
        b.edge_mut(e).unwrap().curve = Some(Curve::from(Line::from_points(
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            3,
        )));
        let eu = b
            .add_edgeuse_record(crate::topology::Edgeuse::default())
            .unwrap();
        b.edgeuse_mut(eu).unwrap().edge = Some(e);
        let vu = b
            .add_vertexuse_record(crate::topology::Vertexuse {
                vertex: Some(v0),
                owner: crate::topology::VertexuseOwner::Edgeuse(Some(eu)),
                ..crate::topology::Vertexuse::default()
            })
            .unwrap();
        let k = Kernel::default();
        let g = VertexEdgeGap::with(&k, &mut b, Some(vu), 0.0).unwrap();
        assert!((g.gap_3d - 1e-3).abs() < 1e-15);
        let (p, q) = Gap::from(g).gap_end_points(&k, &mut b).unwrap();
        assert_eq!(p, Vec3::new(0.0, 0.0, 1e-3));
        assert_eq!(q, Vec3::ZERO);
        // a gap record that leaves its edge parameter undefined has one end point
        let open = VertexEdgeGap {
            edge_t: UNDEF_DOUBLE,
            ..g
        };
        let e = Gap::from(open).gap_end_points(&k, &mut b).unwrap_err();
        assert_eq!(e.heal_failure(), Some(&HealFailure::GapWithoutTwoEnds));
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
    }

    /// Checks finite append maxima, record order, ties and chained appends.
    #[test]
    fn wr90_default_append_matches_scanned_maximum() {
        /// Builds an input through the ordinary insertion API, without appending.
        fn array(lengths: &[f64]) -> GapArray {
            let mut result = GapArray::new();
            for &length in lengths {
                result.add(Gap::from(VertexEdgeGap {
                    gap_3d: length,
                    ..VertexEdgeGap::new()
                }));
            }
            result
        }
        /// Independently scans stored records rather than trusting their maximum cache.
        fn check(array: &GapArray, expected: &[f64]) {
            let lengths: Vec<_> = (0..array.len())
                .map(|i| array.get(i).unwrap().length())
                .collect();
            assert_eq!(lengths, expected);
            let mut max = None;
            for (index, &length) in lengths.iter().enumerate() {
                assert!(length.is_finite() && length >= 0.0);
                if max.is_none_or(|(_, previous)| length > previous) {
                    max = Some((index, length));
                }
            }
            assert_eq!(array.max_gap_index(), max.map(|(index, _)| index));
            assert_eq!(
                array.max_gap_length(),
                max.map_or(0.0, |(_, length)| length)
            );
        }

        let mut dst = array(&[0.5]);
        let src = array(&[1.0, 3.0, 2.0]);
        dst.append(&src);
        check(&dst, &[0.5, 1.0, 3.0, 2.0]);
        assert_eq!(dst.max_gap_index(), Some(2));
        let mut empty = array(&[]);
        empty.append(&src);
        check(&empty, &[1.0, 3.0, 2.0]);
        dst.append(&array(&[]));
        check(&dst, &[0.5, 1.0, 3.0, 2.0]);
        let mut ties = array(&[0.0, 1e-300, 1e300]);
        ties.append(&array(&[1e300, 0.0]));
        check(&ties, &[0.0, 1e-300, 1e300, 1e300, 0.0]);
        let mut chain_source = array(&[0.0]);
        chain_source.append(&array(&[1e-300, 1e300]));
        let mut chain_target = array(&[1.0]);
        chain_target.append(&chain_source);
        check(&chain_target, &[1.0, 0.0, 1e-300, 1e300]);
    }

    /// Checks preserved float bits and IEEE-comparison selection against an independent fold.
    #[test]
    fn wr90_append_matches_sequential_add_for_all_float_classes() {
        /// Constructs a gap carrying the exact requested length.
        fn gap(length: f64) -> Gap {
            Gap::from(VertexEdgeGap {
                gap_3d: length,
                ..VertexEdgeGap::new()
            })
        }
        /// Builds each source array without depending on append's cached-summary behavior.
        fn array(lengths: &[f64]) -> GapArray {
            let mut array = GapArray::new();
            for &length in lengths {
                array.add(gap(length));
            }
            array
        }
        let cases: &[(&[f64], &[f64])] = &[
            (&[1.0], &[f64::NAN, 3.0]),
            (&[f64::NAN], &[1.0, 3.0]),
            (&[], &[f64::NAN, 3.0]),
            (&[1.0], &[f64::NAN, f64::NAN]),
            (&[f64::NEG_INFINITY], &[f64::NAN, f64::INFINITY, 3.0]),
            (&[f64::INFINITY], &[f64::NEG_INFINITY, f64::INFINITY]),
            (&[-4.0], &[-2.0, -3.0]),
            (&[], &[]),
        ];
        for &(dst, src) in cases {
            let mut actual = array(dst);
            actual.append(&array(src));
            let lengths: Vec<_> = dst.iter().chain(src).copied().collect();
            let expected = lengths.iter().copied().enumerate().fold(
                None,
                |max: Option<(usize, f64)>, (index, length)| match max {
                    None => Some((index, length)),
                    Some((_, current)) if length > current => Some((index, length)),
                    _ => max,
                },
            );
            assert_eq!(actual.len(), lengths.len());
            for (index, length) in lengths.iter().enumerate() {
                assert_eq!(
                    actual.get(index).unwrap().length().to_bits(),
                    length.to_bits()
                );
            }
            assert_eq!(actual.max_gap_index(), expected.map(|(index, _)| index));
            assert_eq!(
                actual.max_gap_length().to_bits(),
                expected.map_or(0.0, |(_, length)| length).to_bits()
            );
        }
    }

    /// Checks that an empty destination takes the appended array's maximum.
    #[test]
    fn wr90_gap_array_append_to_empty_array() {
        let g = |l: f64| {
            Gap::from(VertexEdgeGap {
                gap_3d: l,
                ..VertexEdgeGap::new()
            })
        };
        let mut a = GapArray::new();
        a.add(g(1.0));
        a.add(g(4.0));
        a.add(g(2.0));
        assert_eq!(a.max_gap_index(), Some(1));

        let mut b = GapArray::new();
        b.append(&a);
        assert_eq!(b.len(), 3);
        assert_eq!(b.max_gap_index(), Some(1));
        assert_eq!(b.max_gap_length(), 4.0);
    }

    /// Checks that smaller and equal appended maxima retain the earlier selected gap.
    #[test]
    fn wr90_gap_array_append_smaller_or_equal_retains_existing_max() {
        let g = |l: f64| {
            Gap::from(VertexEdgeGap {
                gap_3d: l,
                ..VertexEdgeGap::new()
            })
        };
        let mut a = GapArray::new();
        a.add(g(10.0));
        a.add(g(5.0));
        assert_eq!(a.max_gap_index(), Some(0));

        // Appending an array with strictly smaller gaps preserves a's max index
        let mut b = GapArray::new();
        b.add(g(2.0));
        b.add(g(8.0));
        b.add(g(3.0));
        a.append(&b);
        assert_eq!(a.len(), 5);
        assert_eq!(a.max_gap_index(), Some(0));
        assert_eq!(a.max_gap_length(), 10.0);

        // Appending an array with an equal max gap preserves existing earlier max index
        let mut c = GapArray::new();
        c.add(g(10.0));
        a.append(&c);
        assert_eq!(a.len(), 6);
        assert_eq!(a.max_gap_index(), Some(0));
        assert_eq!(a.max_gap_length(), 10.0);
    }

    /// Checks that an empty source preserves both populated and empty destinations.
    #[test]
    fn wr90_gap_array_append_empty_array() {
        let g = |l: f64| {
            Gap::from(VertexEdgeGap {
                gap_3d: l,
                ..VertexEdgeGap::new()
            })
        };
        let mut a = GapArray::new();
        a.add(g(1.0));
        a.add(g(2.0));
        assert_eq!(a.max_gap_index(), Some(1));

        let empty = GapArray::new();
        a.append(&empty);
        assert_eq!(a.len(), 2);
        assert_eq!(a.max_gap_index(), Some(1));
        assert_eq!(a.max_gap_length(), 2.0);

        let mut empty_target = GapArray::new();
        empty_target.append(&empty);
        assert!(empty_target.is_empty());
        assert_eq!(empty_target.max_gap_index(), None);
        assert_eq!(empty_target.max_gap_length(), 0.0);
    }

    #[test]
    fn certified_triangle_upper_includes_outward_rounding_and_rejects_nan() {
        let shift = Vec3::new(1.0e6, -2.0e6, 5.0e5);
        let a = Point3::new(0.0, 0.0, 0.0) + shift;
        let b = Point3::new(3.0, 4.0, 0.0) + shift;
        let bound = 1.0e-5;
        let hi = certified_triangle_upper(a, b, bound).unwrap();
        assert!(
            hi > 5.0 + bound && hi < 5.0 + bound + 1.0e-9,
            "certified_triangle_upper = {hi} should strictly exceed 5 + bound in own frame"
        );
        assert!(certified_triangle_upper(a, b, f64::NAN).is_none());
        assert!(certified_triangle_upper(a, b, -1.0).is_none());
        assert!(certified_triangle_upper(a, b, f64::INFINITY).is_none());
    }

    /// A helical band (#22991): a quadratic rail of radius 10, 100 degrees and 0.5 / 3.6 mm of
    /// rise a control point, and the rail moved 0.125 along the axis; its turns lie closer
    /// together than its control net's cells are wide.
    fn helical_band() -> Surface {
        let rail: Vec<Point3> = (0..36)
            .map(|i| {
                let a = f64::from(i) * 100f64.to_radians();
                Point3::new(
                    10.0 * det::cos(a),
                    10.0 * det::sin(a),
                    0.5 * a / std::f64::consts::TAU,
                )
            })
            .collect();
        let rows: Vec<Vec<CPoint>> = [0.0, 0.125]
            .into_iter()
            .map(|w| {
                rail.iter()
                    .map(|p| CPoint::from_point(Point3::new(p.x, p.y, p.z + w)))
                    .collect()
            })
            .collect();
        let v: Vec<f64> = [
            vec![0.0; 3],
            (1..34).map(f64::from).collect(),
            vec![34.0; 3],
        ]
        .concat();
        Surface::from(
            BSplineSurface::from_data(
                1,
                35,
                1,
                2,
                3,
                v.len() - 1,
                &rows,
                &[0.0, 0.0, 1.0, 1.0],
                &v,
            )
            .unwrap(),
        )
    }

    #[test]
    fn a_ruling_of_a_helical_band_has_no_gap_to_it() {
        let k = Kernel::default();
        let s = helical_band();
        for v in [15.0, 16.0, 16.5, 17.3] {
            let a = s.evaluate_point(&k, Point2::new(0.0, v)).unwrap();
            let b = s.evaluate_point(&k, Point2::new(1.0, v)).unwrap();
            let line = Curve::from(Line::from_points(a, b, 3));
            let mut f = GapFunction::crv_srf(1e-5, &line, &line.natural_interval(), &s, 20);
            let gap = f.max_gap_sample(&k, false).unwrap().length();
            assert!(gap < 1e-9, "v {v}: {gap}");
        }
    }
}
