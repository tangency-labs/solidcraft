//! Single-face inward offset folds: seam arrangement, clearance and extraction (S3–S5).
//!
//! Upstream: none (solidcore-native).
//! Deviations: candidates are not a distance certificate or a trimmed shell. Both UV
//! preimages are retained and imprinted by the existing topology merger. Callers
//! classify the resulting cells with [`cells`] before [`extract`] retains and certifies
//! the patches for neighbour mating. Unproved arrangements are refused.

pub mod cells;
pub mod extract;

use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::object::ObjectRef;
use crate::kernel::Kernel;
use crate::surface::surface::p2::SurfaceIntersection;
use crate::surface::surface::Surface;
use crate::topology::brep::p7::{merge_self_intersection_curves, SelfIntersectionCurve};
use crate::topology::edge::NotifyEnv;
use crate::topology::{Brep, EdgeId, FaceId};

const OP: &str = "offset::construction::folds";

/// One candidate spatial seam with both preimages on the offset's parameter domain.
/// The intersector's deviation is retained as evidence, not treated as a certificate.
#[derive(Debug, Clone)]
pub struct FoldSeam {
    /// The spatial intersection curve shared by the two parameter branches.
    pub curve: Curve,
    /// Curves on the first and second copies of the same parameter domain.
    pub preimages: [Curve; 2],
    /// Maximum surface residual reported by SSI, in model units.
    pub deviation: f64,
}

/// Trace a sheet against itself, preserving pointer identity so SSI suppresses the
/// trivial diagonal solution. Partial SSI output is never accepted on failure.
///
/// # Errors
/// Returns the SSI error, or an input error if either preimage or deviation is absent
/// or the requested approximation tolerance was not met. Success supplies candidates
/// only: it does not authorise removal of the shell's fold refusal.
pub fn trace_fold_seams(
    kernel: &Kernel,
    offset: &Surface,
    domain: &Extent2d,
    tolerance: f64,
) -> Result<Vec<FoldSeam>> {
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(invalid("fold tracing needs a finite positive tolerance"));
    }
    let intersections = offset.global_surface_intersect(
        kernel,
        domain,
        offset,
        domain,
        [true, true],
        Some(tolerance),
        None,
    )?;
    paired_seams(intersections, tolerance)
}

/// Imprint both preimages into a scratch offset face using the kernel's existing
/// self-intersection merger. Each returned seam initially has four face uses; this
/// is an intermediate arrangement, never a completed shell. S4 must discard the
/// folded cells before S5 checks that exactly two retained uses share each seam.
///
/// # Errors
/// Rejects absent seams or inadequate residual evidence before editing. Propagates
/// topology errors; on failure the caller must discard the scratch B-rep, since the
/// merger may already have imprinted part of a curve.
pub fn imprint_fold_seams(
    kernel: &mut Kernel,
    scratch: &mut Brep,
    face: FaceId,
    seams: &[FoldSeam],
    tolerance: f64,
    env: &mut NotifyEnv<'_>,
    curve_ref: &dyn Fn(EdgeId, i64) -> ObjectRef,
) -> Result<Vec<EdgeId>> {
    if !tolerance.is_finite() || tolerance <= 0.0 || seams.is_empty() {
        return Err(invalid(
            "fold arrangement needs seams and a finite positive tolerance",
        ));
    }
    if !scratch.editing_enabled() {
        return Err(invalid(
            "fold imprinting needs a scratch body in editing state",
        ));
    }
    let mut curves = Vec::new();
    for seam in seams {
        if !seam.deviation.is_finite() || seam.deviation < 0.0 || seam.deviation > tolerance {
            return Err(invalid(
                "fold intersection exceeds its approximation tolerance",
            ));
        }
        let [first, second] = &seam.preimages;
        curves.push(SelfIntersectionCurve {
            curve_3d: seam.curve.clone(),
            uv_curve_1: first.clone(),
            uv_curve_2: second.clone(),
        });
    }
    let seams = merge_self_intersection_curves(
        kernel,
        scratch,
        Some(face),
        tolerance,
        &curves,
        env,
        curve_ref,
    )?;
    // Splitting a boundary can leave its new uses without pcurves. The fold
    // preimages above are explicit; fill only missing boundary curves before S4.
    scratch.refresh_cached_topology();
    crate::topology::brep::p2::create_missing_uv_trim_curves(kernel, scratch)?;
    Ok(seams)
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn paired_seams(result: SurfaceIntersection, tolerance: f64) -> Result<Vec<FoldSeam>> {
    let count = result.curves_3d.len();
    if result.surface1_uv_curves.len() != count
        || result.surface2_uv_curves.len() != count
        || result.deviations.len() != count
    {
        return Err(invalid(
            "fold intersection has incomplete parameter preimages",
        ));
    }
    let mut seams = Vec::new();
    for (((curve, first), second), deviation) in result
        .curves_3d
        .into_iter()
        .zip(result.surface1_uv_curves)
        .zip(result.surface2_uv_curves)
        .zip(result.deviations)
    {
        let (Some(first), Some(second)) = (first, second) else {
            return Err(invalid("fold intersection is missing a parameter preimage"));
        };
        if !deviation.is_finite() || deviation < 0.0 || deviation > tolerance {
            return Err(invalid(
                "fold intersection exceeds its approximation tolerance",
            ));
        }
        seams.push(FoldSeam {
            curve,
            preimages: [first, second],
            deviation,
        });
    }
    Ok(seams)
}
