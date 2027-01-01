//! B-rep pointer validation, the B-rep check and its soundness tests.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp`, `source/SMLib/inc/SmBrep.h`,
//! `source/SMLib/src/SmEdge.cpp`, `source/SMLib/src/NL_CrvBasic.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`validate_pointers`] | `SmBrep::ValidatePointers` |
//! | [`soundness`], [`standing`], [`volume`] | (not upstream) the check at level 2, the manifold test and the volume |
//! | [`slices`] | (not upstream) whether a solid passes through itself where planes cut it |
//! | [`update_tolerances_after_boolean`] | (not upstream) a boolean result's tolerance update, wide vertices centred first |
//! | `check_edge_geometry` | `SmEdge::ValidateGeometry(FALSE)` |
//! | `check_edgeuse_geometry` | `sm_CheckEdgeuseGeometry` |
//!
//! Deviations: object pointers are arena identities; out-parameters are reports and
//! returned pairs. Context identity and the three owning list-head objects are
//! intrinsic to a Rust B-rep. Invalid arena links return errors instead of reading
//! freed memory. The native 100000-step loop guard is retained. There is no
//! input-driven recursion. Local indices cache list membership and spatial
//! candidates; results retain native traversal order. Release builds ignore test
//! requests and run tests whose level is at most the requested level, as upstream.

mod assert_valid;
pub mod crossing;
pub mod slices;
pub(crate) use assert_valid::standalone_curve_assert_valid;
mod pointers;
mod soundness;
pub(crate) mod spatial;
mod wide_vertices;

pub(crate) use assert_valid::{assert_test_face34, edge_ends, edges_read_in_radial_order};
pub use assert_valid::{
    assert_valid, assert_valid_scoped, check_brep, check_brep_full, check_brep_local,
    check_brep_past_tolerances, check_brep_scoped, check_brep_with_keys,
    check_brep_with_keys_scoped, curve_assert_valid, edge_curve_assert_valid,
    validate_and_update_tolerances, BrepCheck, CheckLevel, FailureClass, ToleranceGaps,
    ValidityScope,
};
pub use pointers::validate_geometry;
pub(crate) use pointers::{curve_clears, GROWTH_PAST_RATIO};
pub use pointers::{
    edge_tube_reaches, edge_tube_reaches_trimmed, tolerance_too_wide, validate_pointers,
    vertex_ball_reaches, PointerCheck,
};
pub(crate) use pointers::{validate_pointers_excluding, validate_pointers_traced};
pub use soundness::{cover_rounding_gaps, empty_parameters, lost_manifold};
pub use soundness::{soundness, standing, volume_sign, Soundness, Standing};
pub use wide_vertices::update_tolerances_after_boolean;

use crate::curve::curve::CurveKind;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::assert_array::labels::{EDGEUSE_TYPE, EDGE_TYPE, VERTEX_TYPE};
use crate::geom::assert_array::{AssertArray, AssertReport, ObjectKey, ReportSpec};
use crate::geom::tol::ZONE_TOL_3D;
use crate::kernel::Kernel;
use crate::math::UNDEF_DOUBLE;
use crate::topology::{Brep, BrepId, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "topology::brep::validation";
const BREP_TYPE: i64 = 16011;
const FACE_TYPE: i64 = 16002;
const EDGE_CURVE_SPACE: u64 = 20001;
const UV_TRIM_SPACE: u64 = 20003;

/// The face named as a topology owner by a B-rep validation report.
/// Geometry report keys may identify derived surfaces and carry no face ID.
#[must_use]
pub fn reported_face(report: &AssertReport) -> Option<FaceId> {
    let key = report.owner?.0;
    if report.owner_type != FACE_TYPE || key >> 32 != FACE_TYPE as u64 {
        return None;
    }
    let index = u32::try_from(key & u64::from(u32::MAX)).ok()?;
    Some(FaceId::from_index(index))
}

/// (not upstream) The edge a check report's key names: the edge itself, one of its uses, the UV
/// trim an edge use stores, or the edge's 3D curve. `None` for any other key, and for one whose
/// edge or edge use `b` does not have. `b` is the B-rep the check ran on.
#[must_use]
pub fn edge_of_report_key(b: &Brep, key: ObjectKey) -> Option<EdgeId> {
    let index = u32::try_from(key.0 & u64::from(u32::MAX)).ok()?;
    let space = key.0 >> 32;
    if space == EDGE_TYPE as u64 || space == EDGE_CURVE_SPACE {
        let edge = EdgeId::from_index(index);
        return b.edge(edge).ok().map(|_| edge);
    }
    if space == EDGEUSE_TYPE as u64 || space == UV_TRIM_SPACE {
        return b.edgeuse(EdgeuseId::from_index(index)).ok()?.edge;
    }
    None
}

/// (not upstream) The vertex a check report's key names, `None` for any other key and for a
/// vertex `b` does not have. `b` is the B-rep the check ran on.
#[must_use]
pub fn vertex_of_report_key(b: &Brep, key: ObjectKey) -> Option<VertexId> {
    let index = u32::try_from(key.0 & u64::from(u32::MAX)).ok()?;
    let vertex = VertexId::from_index(index);
    (key.0 >> 32 == VERTEX_TYPE as u64 && b.vertex(vertex).is_ok()).then_some(vertex)
}

/// (not upstream, tangency-labs/solidcraft#37500) Whether a UV trim of `b` has a span that
/// reads as one point by the surface's first derivatives at the middle of the whole trim. The
/// check's `SmBSplineCurve` test 15 also asks that the span's control points coincide on the
/// surface itself, so it can pass a trim this still names. For a caller that compares a result
/// with what it was made from, where the reading at the middle is the wider one.
///
/// # Errors
///
/// Those of the topology walks and of the pole test (an unclamped trim).
pub fn has_trim_pole_at_middle(k: &Kernel, b: &Brep) -> Result<bool> {
    for e in crate::topology::brep::p1::edges(b, None)? {
        for &use_id in &b.edge(e)?.edgeuses {
            let Some(face) = crate::topology::edgeuse::p1::face(b, use_id)? else {
                continue;
            };
            let Some(surface) = b.face(face)?.surface.as_ref() else {
                continue;
            };
            let Some(trim) = crate::topology::edgeuse::p1::uv_trim_curve_pointer(b, use_id)? else {
                continue;
            };
            let spline = match trim.kind() {
                CurveKind::BSpline(spline) => spline,
                CurveKind::Line(line) => &line.base,
                CurveKind::Ellipse(ellipse) => ellipse.base(),
                _ => continue,
            };
            if spline.trim_has_internal_pole(k, Some(surface), ZONE_TOL_3D / 10.0)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn required<T>(value: Option<T>) -> Result<T> {
    value.ok_or_else(|| invalid("missing topology link"))
}

#[derive(Clone, Copy)]
enum Object {
    Topology(EntityRef),
    Surface(FaceId),
    Trim(EdgeuseId),
}

impl From<EntityRef> for Object {
    fn from(entity: EntityRef) -> Self {
        Self::Topology(entity)
    }
}

fn topology_type(entity: EntityRef) -> (i64, &'static str, u32) {
    match entity {
        EntityRef::Brep(x) => (BREP_TYPE, "SmBrep", x.index()),
        EntityRef::Region(x) => (16012, "SmRegion", x.index()),
        EntityRef::Shell(x) => (16013, "SmShell", x.index()),
        EntityRef::Face(x) => (FACE_TYPE, "SmFace", x.index()),
        EntityRef::Faceuse(x) => (16022, "SmFaceuse", x.index()),
        EntityRef::Loop(x) => (16003, "SmLoop", x.index()),
        EntityRef::Loopuse(x) => (16004, "SmLoopuse", x.index()),
        EntityRef::Edge(x) => (EDGE_TYPE, "SmEdge", x.index()),
        EntityRef::Edgeuse(x) => (EDGEUSE_TYPE, "SmEdgeuse", x.index()),
        EntityRef::Vertex(x) => (16021, "SmVertex", x.index()),
        EntityRef::Vertexuse(x) => (16006, "SmVertexuse", x.index()),
    }
}

fn object_info(b: &Brep, object: Object) -> Result<(ObjectKey, i64, &'static str)> {
    let (space, ty, name, index) = match object {
        Object::Topology(e) => {
            let (ty, name, index) = topology_type(e);
            (ty as u64, ty, name, index)
        }
        Object::Surface(f) => {
            let s = required(b.face(f)?.surface.as_ref())?;
            (20002, 15001, s.class_string(), f.index())
        }
        Object::Trim(eu) => {
            // GetUVTrimCurve may resolve to the mate's stored curve.
            let (_, owner) = crate::topology::edgeuse::p1::uv_trim_curve(b, eu)?;
            let owner = required(owner)?;
            let c = required(b.edgeuse(owner)?.uv_trim_curve.as_ref())?;
            (UV_TRIM_SPACE, 14033, c.class_string(), owner.index())
        }
    };
    Ok((ObjectKey((space << 32) | u64::from(index)), ty, name))
}

struct Reports<'a> {
    array: Option<&'a mut AssertArray>,
    failed: bool,
}

impl Reports<'_> {
    fn check(
        &mut self,
        b: &Brep,
        index: u64,
        passed: bool,
        owner: impl Into<Object>,
    ) -> Result<bool> {
        self.record(b, index, passed, owner.into(), UNDEF_DOUBLE, UNDEF_DOUBLE)
    }

    fn value(
        &mut self,
        b: &Brep,
        index: u64,
        passed: bool,
        owner: impl Into<Object>,
        tol: f64,
        value: f64,
    ) -> Result<bool> {
        self.record(b, index, passed, owner.into(), tol, value)
    }

    /// Not upstream (#21105): a warning of list 1 ([`crate::geom::assert_array::labels::WARNINGS`]),
    /// reported (`!m_bOK`) without failing the pass.
    fn warning(&mut self, b: &Brep, index: u64, owner: impl Into<Object>) -> Result<()> {
        let failed = self.failed;
        self.record(b, index, false, owner.into(), UNDEF_DOUBLE, UNDEF_DOUBLE)?;
        self.failed = failed;
        Ok(())
    }

    /// A report of list 1 (`SmBrep`'s pointer tests), which names no other object.
    fn record(
        &mut self,
        b: &Brep,
        index: u64,
        passed: bool,
        owner: Object,
        tol: f64,
        value: f64,
    ) -> Result<bool> {
        self.failed |= !passed;
        let Some(array) = self.array.as_deref_mut() else {
            return Ok(passed);
        };
        if passed {
            array.set_last_add(false);
            return Ok(true);
        }
        let (owner, owner_type, owner_name) = object_info(b, owner)?;
        array.add_unique_delete_duplicate(AssertReport::new(ReportSpec {
            reporter: Some(
                object_info(b, Object::Topology(EntityRef::Brep(BrepId::from_index(0))))?.0,
            ),
            test_index: index,
            test_class: BREP_TYPE,
            owner: Some(owner),
            owner_type,
            owner_type_string: Some(owner_name),
            other: None,
            other_type: 0,
            other_type_string: Some("NULL"),
            tol3d: crate::geom::tol::tol3d(tol),
            value,
            list_index: 1,
            message: None,
        })?);
        Ok(false)
    }
}
