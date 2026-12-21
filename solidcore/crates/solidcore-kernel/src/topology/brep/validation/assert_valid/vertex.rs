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

use std::collections::BTreeMap;

use super::{base, class, seams, Cx, NetGapCache};
use crate::error::{EntityRef, Result};
use crate::kernel::Kernel;
use crate::topology::{vertexuse as tvu, Brep, VertexId, VertexuseId, VertexuseOwner};

/// Precomputed read-only geometric vertex checks, run in parallel across dirty vertices on
/// `&Brep` by [`precompute_vertices_readonly`] and consumed in native vertex order by [`vertex`].
pub(super) struct VertexReadonly {
    /// Whether Test #1 was already certified on `&Brep` (`(true, 0.0)`).
    test1_proven: bool,
    /// Per-vertexuse read-only `is_sector_missing_seam` outcomes (`None` => fall back to serial).
    missing_seam: BTreeMap<VertexuseId, bool>,
}

/// Precomputes read-only vertex certification (Test #1) and sector missing-seam checks (Test #5)
/// in parallel across dirty vertices via [`super::precompute`] without cloning `b`.
pub(super) fn precompute_vertices_readonly(
    k: &mut Kernel,
    b: &Brep,
    vertices: &[VertexId],
    cx: &Cx<'_>,
) -> Result<BTreeMap<VertexId, Result<VertexReadonly>>> {
    if vertices.len() < 16 || crate::beside::declines(k) {
        return Ok(BTreeMap::new());
    }
    let need0 = cx.rep.need(0);
    let mut work: Vec<VertexId> = Vec::new();
    for &v in vertices {
        if !crate::geom::check_memo::vertex_clean(k, v) {
            work.push(v);
        }
    }
    if work.len() < 16 {
        return Ok(BTreeMap::new());
    }
    let memoize = k.memoize_curve_caches;
    super::precompute(k, &work, |wk, &v| {
        let test1_proven = if memoize {
            certify_vertex1_readonly(wk, b, v).unwrap_or(false)
        } else {
            false
        };
        let mut missing_seam = BTreeMap::new();
        if need0 {
            if let Ok(rec) = b.vertex(v) {
                let mut points = tvu::UvPoints::default();
                for &vu in &rec.vertexuses {
                    if let Ok(Some(m)) =
                        tvu::is_sector_missing_seam_read_only_with(wk, b, vu, true, &mut points)
                    {
                        missing_seam.insert(vu, m.missing);
                    }
                }
            }
        }
        (
            v,
            Ok(VertexReadonly {
                test1_proven,
                missing_seam,
            }),
        )
    })
}

/// Read-only fast path of [`seams::assert_test_vertex1_certified`] on `&Brep`.
fn certify_vertex1_readonly(k: &Kernel, b: &Brep, v: VertexId) -> Result<bool> {
    let tolerance = seams::vertex1_tolerance(k, b, v)?;
    let mut net_gaps = NetGapCache::default();
    for vu in crate::topology::vertex::vertexuses(b, v)? {
        if !tvu::has_vertex_face_gap(b, vu)? {
            continue;
        }
        let cached = b.vertexuse(vu)?.vertex_face_gap;
        if cached.is_init() {
            if cached.gap_3d > tolerance {
                return Ok(false);
            }
            continue;
        }
        let face = match tvu::faceuse(b, vu)? {
            Some(fu) => b.faceuse(fu)?.face,
            None => None,
        };
        let Some(f) = face else {
            return Ok(false);
        };
        if super::brep::try_certify_vertex_face_gap(k, b, f, v, vu, None, tolerance, &mut net_gaps)?
            .is_none()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `SmVertex::AssertValid(SM_NO_WALK)`.
pub(super) fn vertex(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    v: VertexId,
    pre: Option<Result<VertexReadonly>>,
) -> Result<bool> {
    const C: i64 = class::VERTEX;
    let pre = pre.and_then(Result::ok);
    let this = EntityRef::Vertex(v);
    let mut rtn = true;

    // call the base class AssertValid
    if cx.bases() {
        rtn &= base::owning(b, cx, this)?;
    }

    // not upstream: the geometric tests of a vertex whose neighbourhood passed them on a
    // body before are skipped ([`crate::geom::check_memo`]); the structural ones run
    let geo = !crate::geom::check_memo::vertex_clean(k, v);
    let stamps_before = b.write_stamps();

    // 1: Vertex location must meet its faces within its local tolerance;
    // the check runs at every level, its report is level 2
    let (located, max_gap) = if !geo || pre.as_ref().is_some_and(|p| p.test1_proven) {
        (true, 0.0)
    } else {
        seams::assert_test_vertex1_certified(k, b, v, &mut cx.net_gaps)?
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
    let can_use_pre = b.write_stamps() == stamps_before;
    let pre_seams = if can_use_pre {
        pre.map(|p| p.missing_seam)
    } else {
        None
    };
    let mut points = tvu::UvPoints::default();
    for vu in b.vertex(v)?.vertexuses.clone() {
        let pre_missing = pre_seams.as_ref().and_then(|m| m.get(&vu).copied());
        rtn &= vertexuse(k, b, cx, vu, geo, &mut points, pre_missing)?;
    }

    // all done
    Ok(rtn)
}

/// `SmVertexuse::AssertValid(SM_NO_WALK)`.
fn vertexuse(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    vu: VertexuseId,
    geo: bool,
    points: &mut tvu::UvPoints,
    pre_missing: Option<bool>,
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
    let missing_seam = if !geo {
        false
    } else if let Some(m) = pre_missing {
        m
    } else {
        tvu::is_sector_missing_seam_with(k, b, vu, true, points)?.missing
    };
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
