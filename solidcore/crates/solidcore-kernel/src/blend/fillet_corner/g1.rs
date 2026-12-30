//! `TestG1Continuity`: whether two surfaces meet with G1 continuity along a curve.

use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{rad_to_deg, Vec3, EFF_ZERO_SQ, PI};
use crate::topology::{edge, Brep, EdgeId, VertexId};

const OP_G1: &str = "blend::fillet_corner::p1::test_g1_continuity";

/// The angle (degrees) within which two blended edges meeting at a vertex continue each other
/// ([`test_g1_continuity`]): `SetFilletParameters`' tangency tolerance when none is given. Their
/// rounds run on into each other there, where they meet at a corner past it.
pub const CORNER_TANGENCY_DEG: f64 = 10.0;

/// The reason of the inputs upstream dereferences null on.
pub const NULL_DEREF: &str = "upstream dereferences null";

/// A status upstream ignores: `Unported` propagates, anything else gives `fallback`.
pub fn ignored<T>(r: Result<T>, fallback: T) -> Result<T> {
    match r {
        Ok(v) => Ok(v),
        Err(e)
            if matches!(
                e,
                SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }
            ) || e.is_not_certified() =>
        {
            Err(e)
        }
        Err(_) => Ok(fallback),
    }
}

/// `pCrv->Evaluate(t, 1, TRUE, aPV)`: position and tangent, `None` when the
/// evaluation fails (only [`SolidError::Unported`] propagates).
fn evaluate_tangent(k: &Kernel, curve: &Curve, t: f64) -> Result<Option<[Vec3; 2]>> {
    let pv = ignored(curve.evaluate(k, t, 1, true, true).map(Some), None)?;
    Ok(match pv.as_deref() {
        Some([p, d, ..]) => Some([*p, *d]),
        _ => None,
    })
}

/// `sm_TestG1Continuity`: whether the end tangents of `edge1` and `edge2` at `vert`
/// are within `ang_tol_deg` degrees of parallel (either sense). Returns the flag and
/// the angle in degrees (`pdAngDeg`, set only when both tangents are longer than
/// `SM_EFF_ZERO`). `false` when any of the three is missing.
///
/// Edge 1 is evaluated at the end of its interval at `vert` (its start when `vert` is
/// its start vertex); edge 2 at the start of its interval when `vert` is its start
/// vertex and it is not edge 1, else at the end.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge without a curve (upstream dereferences
/// null). An end tangent that cannot be evaluated gives `(false, None)` (the fork's
/// change, tangency-labs/smlib 66b02de; upstream compared the unset `SM_UNDEF_DOUBLE`
/// vectors).
pub fn test_g1_continuity(
    k: &Kernel,
    b: &Brep,
    vert: Option<VertexId>,
    edge1: Option<EdgeId>,
    edge2: Option<EdgeId>,
    ang_tol_deg: f64,
) -> Result<(bool, Option<f64>)> {
    // no work - not given 3 valid pointers
    let (Some(vert), Some(edge1), Some(edge2)) = (vert, edge1, edge2) else {
        return Ok((false, None));
    };

    let crv1 =
        edge::curve(b, edge1)?.ok_or_else(|| SolidError::invalid_input(OP_G1, NULL_DEREF))?;
    let ivl1 = edge::interval(b, edge1)?;
    let param1 = if edge::start_vertex(b, edge1)? == Some(vert) {
        ivl1.min()
    } else {
        ivl1.max()
    };

    // get Edge1 tangent at vertex (fork 66b02de: none is no tangency)
    let Some(pv1) = evaluate_tangent(k, crv1, param1)? else {
        return Ok((false, None));
    };

    let crv2 =
        edge::curve(b, edge2)?.ok_or_else(|| SolidError::invalid_input(OP_G1, NULL_DEREF))?;
    let ivl2 = edge::interval(b, edge2)?;
    let param2 = if edge2 == edge1 || edge::start_vertex(b, edge2)? != Some(vert) {
        ivl2.max()
    } else {
        ivl2.min()
    };

    // get Edge2 tangent at vertex (fork 66b02de: none is no tangency)
    let Some(pv2) = evaluate_tangent(k, crv2, param2)? else {
        return Ok((false, None));
    };

    if pv1[1].length_squared() > EFF_ZERO_SQ && pv2[1].length_squared() > EFF_ZERO_SQ {
        // get angle (degrees) between Edge1 and Edge2 endTangents (SE: 0 on failure)
        let mut ang = ignored(pv1[1].angle_between(pv2[1]), 0.0)?;
        if ang > PI / 2.0 {
            ang = PI - ang;
        }
        let ang_deg = rad_to_deg(ang);

        // check for in tolerance angle
        return Ok((ang_deg < ang_tol_deg, Some(ang_deg)));
    }

    // endTangents are not within tolerance
    Ok((false, None))
}
