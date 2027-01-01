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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::boolean::api_brep::boolean_difference;
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    /// A 40 x 20 x 10 block from the origin.
    fn block(k: &mut Kernel) -> Brep {
        create_box(k, Point3::ZERO, 40.0, 20.0, 10.0).unwrap()
    }

    /// The block with a hole of radius 3 straight down through it at (`x`, 10).
    fn holed(k: &mut Kernel, x: f64) -> Brep {
        let b = block(k);
        let tool = create_cylinder(k, Point3::new(x, 10.0, -5.0), 3.0, 20.0).unwrap();
        boolean_difference(k, b, tool).unwrap()
    }

    #[test]
    fn a_slab_that_keeps_one_section_has_nothing_crossing_it() {
        let mut k = Kernel::default();
        // The body is the slab: its end faces are the caps at the two levels.
        let b = block(&mut k);
        assert_eq!(band(&b, X, 0.0, 40.0, 1e-9).unwrap(), None);
        assert_eq!(band(&b, Z, 0.0, 10.0, 1e-9).unwrap(), None);
        // A hole running along the direction is a wall of the slab.
        let h = holed(&mut k, 20.0);
        assert_eq!(band(&h, Z, 0.0, 10.0, 1e-9).unwrap(), None);
        // A direction with no length is refused, not read as a prism.
        assert!(band(&b, [0.0; 3], 0.0, 40.0, 1e-9).is_err());
    }

    #[test]
    fn a_crossing_face_is_named_with_a_point_on_it() {
        let mut k = Kernel::default();
        // An end face between the levels is a step.
        let b = block(&mut k);
        let (crossing, _) = band(&b, X, -5.0, 40.0, 1e-9).unwrap().unwrap();
        assert_eq!(crossing, Crossing::Step);
        // The hole at (20, 10) across x is a sideways round, named at a point on its own face
        // (within its 6 mm and the block's height), not at its axis's origin below the block.
        let h = holed(&mut k, 20.0);
        let (crossing, at) = band(&h, X, 0.0, 40.0, 1e-9).unwrap().unwrap();
        assert_eq!(crossing, Crossing::SidewaysRound);
        let inside = |v: f64, lo: f64, hi: f64| v >= lo - 1e-6 && v <= hi + 1e-6;
        assert!(
            inside(at[0], 17.0, 23.0) && inside(at[1], 7.0, 13.0) && inside(at[2], 0.0, 10.0),
            "{at:?}"
        );
    }

    #[test]
    fn the_longest_run_middle_skips_a_crossing_face_and_is_measured_from_a_point() {
        let mut k = Kernel::default();
        // The hole at x = 10 spans x 7…13: the runs along x are 0…7 and 13…40, the longest's
        // middle 26.5 from the block's side at x = 0.
        let h = holed(&mut k, 10.0);
        let at = longest_run_middle(&k, &h, X, None).unwrap().unwrap();
        assert!((at - 26.5).abs() < 1e-6, "{at}");
        // From a point on the face at x = 40 the same middle is 13.5 behind it.
        let at = longest_run_middle(&k, &h, X, Some([40.0, 3.0, 3.0]))
            .unwrap()
            .unwrap();
        assert!((at + 13.5).abs() < 1e-6, "{at}");
        // Along z the hole runs with the direction: the whole height is one run.
        let at = longest_run_middle(&k, &h, Z, None).unwrap().unwrap();
        assert!((at - 5.0).abs() < 1e-6, "{at}");
        // A plain block's one run is all of it: its middle.
        let b = block(&mut k);
        let at = longest_run_middle(&k, &b, X, None).unwrap().unwrap();
        assert!((at - 20.0).abs() < 1e-6, "{at}");
    }
}
