//! Whether a body keeps one section along a direction: the slab between two levels checked face
//! by face, and the longest run where it does. General prism queries over the faces, used by
//! SolidCraft's Stretch (its issue 20512) to find where a body can be cut and lengthened, and by
//! anything else that asks where a body is a prism along a direction.
//!
//! Not upstream: SolidCraft's, moved here from its Stretch (docs/layers.md §1). Deviations: none
//! (no upstream counterpart). No recursion.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests, kept as written

use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::prism::measure::{
    cylinder_of, face_points, outward_is_natural, plane_of, walk, wall_error,
};
use crate::query::api_queries::{brep_bounding_box, get_faces};
use crate::query::face::p1::calculate_bounding_box;
use crate::topology::Brep;
use crate::{Result, SolidError};

/// How far from square or parallel a face may be and still count as a wall or a cap (one less
/// the cosine).
pub const SQUARE: f64 = 1e-9;

/// What crosses a slab and keeps it from being a prism along the direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crossing {
    /// A flat face square to the direction inside the slab: a step.
    Step,
    /// A flat face neither square to the direction nor along it.
    SlopedFace,
    /// A cylinder whose axis is not the direction: a sideways hole or boss.
    SidewaysRound,
    /// Any other face: a cone, a ball, a round, a free-form face.
    CurvedFace,
}

fn unit(normal: [f64; 3], operation: &'static str) -> Result<Vec3> {
    Vec3::from(normal)
        .unitize()
        .map_err(|_| SolidError::InvalidInput {
            operation,
            reason: "the direction has no length",
        })
}

/// Whether the slab of `b` from level `lo` to `hi` along `normal` is a prism along it: every face
/// a cap at `lo` or `hi` (within `eps`), a flat wall square to the levels, a cylinder with its
/// axis along `normal`, or a net ruled along it (within `eps`). `None` when it is; else what
/// crosses, with a point on that face.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a direction with no length; the kernel's, reading the faces.
pub fn band(
    b: &Brep,
    normal: [f64; 3],
    lo: f64,
    hi: f64,
    eps: f64,
) -> Result<Option<(Crossing, [f64; 3])>> {
    let n = unit(normal, "band")?;
    let mut work = 2_000_000usize;
    for f in get_faces(b)? {
        let face = b.face(f)?;
        let point = outward_is_natural(b, f)
            .and_then(|natural| walk(b, f, natural))
            .and_then(|w| face_points(b, &w).next());
        let crosses = |crossing: Crossing| Some((crossing, point.unwrap_or(Vec3::ZERO).to_array()));
        let Some(surface) = face.surface.as_ref() else {
            return Ok(crosses(Crossing::CurvedFace));
        };
        if let Some((_, pn)) = plane_of(surface) {
            let c = pn.dot(n).abs();
            if 1.0 - c <= SQUARE {
                let level = point.map_or(f64::NAN, |p| p.dot(n));
                if (level - lo).abs() <= eps || (level - hi).abs() <= eps {
                    continue;
                }
                return Ok(crosses(Crossing::Step));
            }
            if c > SQUARE.sqrt() {
                return Ok(crosses(Crossing::SlopedFace));
            }
            continue;
        }
        if let Some((_, axis, _)) = cylinder_of(surface) {
            if 1.0 - axis.dot(n).abs() > SQUARE {
                // A point on the face: the axis's origin may lie off the body.
                return Ok(crosses(Crossing::SidewaysRound));
            }
            continue;
        }
        match wall_error(surface, n, hi - lo, &mut work, true) {
            Some(e) if e <= eps => {}
            _ => return Ok(crosses(Crossing::CurvedFace)),
        }
    }
    Ok(None)
}

/// The middle of the longest run of `b` along `normal` where it is a prism (every face crossing
/// it a wall along the normal), as the distance from the picked point `from` along the normal,
/// else from the body's least level along it. A flat face square to the normal breaks the run at
/// its level; any other face that is not such a wall breaks it over its box's reach along the
/// normal. The middle of the body when no run is left. `None` for a body with no length along
/// the normal.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a direction with no length; the kernel's, reading the faces
/// and their boxes.
pub fn longest_run_middle(
    k: &Kernel,
    b: &Brep,
    normal: [f64; 3],
    from: Option<[f64; 3]>,
) -> Result<Option<f64>> {
    let n = unit(normal, "longest_run_middle")?;
    let [lo, hi] = brep_bounding_box(k, b, true)?.span_along(Point3::ZERO, n);
    let size = hi - lo;
    if !(size.is_finite() && size > 0.0) {
        return Ok(None);
    }
    let mut breaks: Vec<[f64; 2]> = Vec::new();
    let mut work = 2_000_000usize;
    for f in get_faces(b)? {
        let face = b.face(f)?;
        let wall = face.surface.as_ref().is_some_and(|surface| {
            if let Some((_, pn)) = plane_of(surface) {
                return pn.dot(n).abs() <= SQUARE.sqrt();
            }
            if let Some((_, axis, _)) = cylinder_of(surface) {
                return 1.0 - axis.dot(n).abs() <= SQUARE;
            }
            wall_error(surface, n, size, &mut work, false).is_some_and(|e| e <= size * 1e-9)
        });
        if wall {
            continue;
        }
        let [a, z] = calculate_bounding_box(k, b, f, true)?.span_along(Point3::ZERO, n);
        breaks.push([a, z]);
    }
    breaks.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let (mut best, mut best_len) = ((lo + hi) / 2.0, 0.0);
    let mut reached = lo;
    for [a, z] in breaks.iter().copied().chain([[hi, hi]]) {
        if a > reached && a - reached > best_len {
            best_len = a - reached;
            best = (a + reached) / 2.0;
        }
        reached = reached.max(z);
    }
    let base = from.map_or(lo, |p| Point3::from(p).dot(n));
    Ok(Some(best - base))
}
