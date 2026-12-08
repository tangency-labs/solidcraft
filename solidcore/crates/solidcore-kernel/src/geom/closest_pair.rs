//! The closest points of two faces, settled from a start: each face's projection is given as a
//! closure, and the points go back and forth between the faces until they stop moving
//! ([`settle`]).
//!
//! Not upstream: SolidCraft's clearance (`inspect.clearance`) settles the face pairs its meshes
//! put nearest.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::geom::vector3d::Point3;

/// The most back-and-forth rounds [`settle`] takes.
const MAX_ROUNDS: usize = 400;

/// The closest points `(distance, p on a, q on b)` reached from `start` by projecting onto `b`,
/// then `a`, and so on until neither point moves by more than `1e-12 · scale`.
///
/// Between faces that nearly follow each other (a ball in a socket of almost its radius) each
/// round moves the points only a little way along the gap, always the same way: after a round
/// the points go on along that way, twice as far each time, while the gap gets smaller.
/// `None` when a projection fails or the distance is not finite.
pub fn settle(
    mut project_a: impl FnMut(Point3) -> Option<Point3>,
    mut project_b: impl FnMut(Point3) -> Option<Point3>,
    start: Point3,
    scale: f64,
) -> Option<(f64, Point3, Point3)> {
    let mut q = project_b(start)?;
    let mut p = project_a(q)?;
    for _ in 0..MAX_ROUNDS {
        let mut q2 = project_b(p)?;
        let mut p2 = project_a(q2)?;
        let step = p2 - p;
        let mut far = 1.0;
        while far < 1e6 {
            let Some(pc) = project_a(p2 + step * far) else {
                break;
            };
            let Some(qc) = project_b(pc) else { break };
            if pc.distance(qc).partial_cmp(&p2.distance(q2)) != Some(core::cmp::Ordering::Less) {
                break;
            }
            (p2, q2) = (pc, qc);
            far *= 2.0;
        }
        let moved = p2.distance(p).max(q2.distance(q));
        p = p2;
        q = q2;
        if moved <= 1e-12 * scale {
            break;
        }
    }
    let d = p.distance(q);
    d.is_finite().then_some((d, p, q))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector3d::Vec3;

    /// The point of a sphere (centre `c`, radius `r`) nearest `x`.
    fn onto_sphere(c: Point3, r: f64, x: Point3) -> Option<Point3> {
        let d = x - c;
        let l = d.length();
        (l > 0.0).then(|| c + d * (r / l))
    }

    /// A ball of radius 5 in a socket of radius 5 + gap whose centre is 1e-3 off the ball's
    /// (#27102): the gap between them is the socket's radius less the ball's and the offset,
    /// reached from a start well round the side.
    #[test]
    fn a_ball_in_its_socket_settles_to_the_gap() {
        let (ball, socket) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(1e-3, 0.0, 0.0));
        for gap in [0.0012, 0.002, 0.01] {
            let r = 5.0 + gap;
            let (d, p, q) = settle(
                |x| onto_sphere(ball, 5.0, x),
                |x| onto_sphere(socket, r, x),
                Vec3::new(0.0, 5.0, 0.0),
                10.0,
            )
            .expect("settles");
            assert!((d - (gap - 1e-3)).abs() < 1e-6, "gap {gap}: {d}");
            assert!(p.x > 4.999 && q.x > 4.999, "gap {gap}: {p:?} {q:?}");
        }
    }
}
