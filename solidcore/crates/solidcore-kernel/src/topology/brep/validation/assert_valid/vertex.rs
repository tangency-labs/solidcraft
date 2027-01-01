//! The vertex and vertex-use checks.
//!
//! Upstream: `source/SMLib/src/SmVertex.cpp`, `SmVertexuse.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `vertex` | `SmVertex::AssertValid` |
//! | `vertexuse` | `SmVertexuse::AssertValid` |
//!
//! Deviations: the vertex's local tolerance bounds its face gaps, with the body's
//! intersection tolerance as a floor; a tolerance past twice Test #82's limit excuses
//! nothing (see `seams`). Not upstream: one vertex's check solves each use's UV point for
//! its sector tests once while the B-rep is unwritten (`vertexuse::UvPoints`).

use super::{base, class, seams, Cx};
use crate::curve::curve::CurveKind;
use crate::error::{EntityRef, Result};
use crate::kernel::Kernel;
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{vertexuse as tvu, Brep, VertexId, VertexuseId, VertexuseOwner};

/// `SmVertex::AssertValid(SM_NO_WALK)`.
pub(super) fn vertex(k: &mut Kernel, b: &mut Brep, cx: &mut Cx<'_>, v: VertexId) -> Result<bool> {
    const C: i64 = class::VERTEX;
    let this = EntityRef::Vertex(v);
    let mut rtn = true;

    // call the base class AssertValid
    if cx.bases() {
        rtn &= base::owning(b, cx, this)?;
    }

    // not upstream: the geometric tests of a vertex whose neighbourhood passed them on a
    // body before are skipped ([`crate::geom::check_memo`]); the structural ones run
    let geo = !crate::geom::check_memo::vertex_clean(k, v);

    // 1: Vertex location must meet its faces within its local tolerance;
    // the check runs at every level, its report is level 2
    let (located, max_gap) = if geo {
        seams::assert_test_vertex1_certified(k, b, v, &mut cx.net_gaps)?
    } else {
        (true, 0.0)
    };
    if !located {
        // Local uncertainty with SmTol::GetXSectTol3d(GetBrep()) as the floor.
        let xsect_tol = seams::vertex1_tolerance(k, b, v)?;
        if max_gap > xsect_tol {
            let ok = !cx.rep.need(2);
            rtn &= cx
                .rep
                .this_value(b, C, this, 1, ok, xsect_tol, || max_gap)?;
        }
    }

    // 2: Vertex has multiple Vertexuse Vertex/Face connections one of which is a
    // VertexLoop
    let ok = !cx.rep.need(0) || seams::vertex_check_pointers(k, b, v)?;
    rtn &= cx.rep.this_bool(b, C, this, 2, ok)?;

    // Check all connected Vertexuses; not upstream: the UV points their sector tests
    // solve are kept while the B-rep is unwritten (`tvu::UvPoints`)
    let mut points = tvu::UvPoints::default();
    for vu in b.vertex(v)?.vertexuses.clone() {
        rtn &= vertexuse(k, b, cx, vu, geo, &mut points)?;
    }

    // all done
    Ok(rtn)
}

/// Not upstream (under `Kernel::memoize_curve_caches`): proves Vertexuse Test 5
/// (`is_sector_missing_seam_with` -> `false`) without computing the UV sector when `vu`
/// lies on a `Plane` face (`Plane::is_on_seam` is unconditionally `(false, Neither)`),
/// every topology link that `compute_uv_sector_with` requires is intact, both incident
/// edges carry finite analytic curves (`Line` or `Ellipse`), and all incident UV trims
/// already exist (so `ok_to_make = true` has no trim-building side effect).
fn planar_vertexuse_cannot_miss_seam(k: &Kernel, b: &Brep, vu: VertexuseId) -> Result<bool> {
    if !k.memoize_curve_caches {
        return Ok(false);
    }
    let VertexuseOwner::Edgeuse(Some(beg)) = b.vertexuse(vu)?.owner else {
        return Ok(false);
    };
    let Some(fu) = tvu::faceuse(b, vu)? else {
        return Ok(false);
    };
    let Some(f) = b.faceuse(fu)?.face else {
        return Ok(false);
    };
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
        return Ok(false);
    }
    let Some(v) = tvu::vertex(b, vu)? else {
        return Ok(false);
    };
    if tvu::loopuse(b, vu)?.is_none() {
        return Ok(false);
    }
    let Some(end) = eu1::corner_mate_edgeuse(b, beg, Some(v))? else {
        return Ok(false);
    };
    let Some(m) = eu1::mate(b, end)? else {
        return Ok(false);
    };
    let Some(end_vu) = b.edgeuse(m)?.vertexuse else {
        return Ok(false);
    };
    let VertexuseOwner::Edgeuse(Some(end_eu)) = b.vertexuse(end_vu)?.owner else {
        return Ok(false);
    };
    let (Some(beg_cw), Some(end_cw)) = (b.edgeuse(beg)?.cw, b.edgeuse(end_eu)?.cw) else {
        return Ok(false);
    };
    if eu1::uv_trim_curve(b, beg)?.0.is_none()
        || eu1::uv_trim_curve(b, beg_cw)?.0.is_none()
        || eu1::uv_trim_curve(b, end_eu)?.0.is_none()
        || eu1::uv_trim_curve(b, end_cw)?.0.is_none()
    {
        return Ok(false);
    }
    let (Some(beg_edge), Some(end_edge)) = (b.edgeuse(beg)?.edge, b.edgeuse(end)?.edge) else {
        return Ok(false);
    };
    for e in [beg_edge, end_edge] {
        let edge = b.edge(e)?;
        if !(edge.interval.min().is_finite() && edge.interval.max().is_finite()) {
            return Ok(false);
        }
        let Some(curve) = edge.curve.as_ref() else {
            return Ok(false);
        };
        if !matches!(curve.kind(), CurveKind::Line(_) | CurveKind::Ellipse(_)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `SmVertexuse::AssertValid(SM_NO_WALK)`.
fn vertexuse(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    vu: VertexuseId,
    geo: bool,
    points: &mut tvu::UvPoints,
) -> Result<bool> {
    const C: i64 = class::VERTEXUSE;
    let this = EntityRef::Vertexuse(vu);
    let mut rtn = true;

    // call the base class AssertValid
    if cx.bases() {
        rtn &= base::topology(b, cx, this)?;
    }

    // 0: SmVertexuse and the objects it attaches to need to share common contexts;
    // 1: its type matches its owner's (intrinsic: one enum)
    let owner = b.vertexuse(vu)?.owner;
    let has_owner = matches!(
        owner,
        VertexuseOwner::Edgeuse(Some(_))
            | VertexuseOwner::Loopuse(Some(_))
            | VertexuseOwner::Shell(Some(_))
    );
    if has_owner {
        rtn &= cx.rep.this_bool(b, C, this, 0, true)?;
        rtn &= cx.rep.this_bool(b, C, this, 1, true)?;
    }

    // 5: Vertexuse->Sector contains a FaceSrf->Seam not marked by SeamEdge
    let missing_seam = geo
        && !planar_vertexuse_cannot_miss_seam(k, b, vu)?
        && tvu::is_sector_missing_seam_with(k, b, vu, true, points)?.missing;
    rtn &= cx
        .rep
        .this_bool(b, C, this, 5, !cx.rep.need(0) || !missing_seam)?;

    // 6: Vertexuse connects to Faceuse for LoopuseTypes and EdgeuseTypes not connected
    // to wires
    if matches!(
        owner,
        VertexuseOwner::Loopuse(_) | VertexuseOwner::Edgeuse(_)
    ) {
        let edge = match tvu::edgeuse(b, vu)? {
            Some(eu) => b.edgeuse(eu)?.edge,
            None => None,
        };
        let ok = !cx.rep.need(0)
            || tvu::faceuse(b, vu)?.is_some()
            || match edge {
                Some(e) => tvu::edge_is_wire(b, e)?,
                None => false,
            };
        rtn &= cx.rep.this_bool(b, C, this, 6, ok)?;
    }

    // all done
    Ok(rtn)
}
