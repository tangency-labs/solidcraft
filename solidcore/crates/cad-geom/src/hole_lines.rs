//! The lines a hole is placed from on its flat face (tangency-labs/solidcraft#33236): a reference
//! edge or a design axis taken onto the face's plane, the side of such a line a point lies on,
//! and whether two of them cross. The document keeps the references and their messages; the
//! maths is here, as every geometric step of the app is (`solidcore/docs/layers.md`).

use crate::vector::{cross, dot, length, scaled, unit};

/// A line on a face's plane: a point on it, its unit direction, and the unit direction across it
/// in the plane (the plane's normal crossed with `along`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaneLine {
    /// A point on the line: the edge's middle, or the axis's point taken onto the plane.
    pub point: [f64; 3],
    /// The line's unit direction.
    pub along: [f64; 3],
    /// The unit direction across the line, in the plane.
    pub across: [f64; 3],
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Whether every coordinate of `p` is finite: [`unit`] passes a NaN length, so a NaN or
/// infinite point or direction would make a line of NaNs (#34880 review).
fn finite(p: [f64; 3]) -> bool {
    p.iter().all(|x| x.is_finite())
}

/// `line` when its point and directions are finite.
fn checked(line: PlaneLine) -> Option<PlaneLine> {
    [line.point, line.along, line.across]
        .into_iter()
        .all(finite)
        .then_some(line)
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// `q` taken along `normal` (a unit vector) onto the plane through `origin`.
#[must_use]
pub fn onto_plane(q: [f64; 3], origin: [f64; 3], normal: [f64; 3]) -> [f64; 3] {
    sub(q, scaled(normal, dot(sub(q, origin), normal)))
}

/// The edge from `a` to `z` taken onto the plane through `origin` with unit `normal`: through its
/// middle, along it. `None` where the edge is square to the plane (no direction is left), or
/// an input is not finite.
#[must_use]
pub fn edge_on_plane(
    a: [f64; 3],
    z: [f64; 3],
    origin: [f64; 3],
    normal: [f64; 3],
) -> Option<PlaneLine> {
    if ![a, z, origin, normal].into_iter().all(finite) {
        return None;
    }
    let (a, z) = (onto_plane(a, origin, normal), onto_plane(z, origin, normal));
    let along = unit(sub(z, a))?;
    let across = unit(cross(normal, along))?;
    checked(PlaneLine {
        point: scaled(add(a, z), 0.5),
        along,
        across,
    })
}

/// The design axis through `through` along `axis` taken onto the plane through `origin` with unit
/// `normal`: its part along the plane, through the foot of `through`. `None` where the axis is
/// square to the plane (its part along the plane is not a direction the axis has), or an input
/// is not finite. The length of `axis` does not matter.
#[must_use]
pub fn axis_on_plane(
    through: [f64; 3],
    axis: [f64; 3],
    origin: [f64; 3],
    normal: [f64; 3],
) -> Option<PlaneLine> {
    if ![through, axis, origin, normal].into_iter().all(finite) {
        return None;
    }
    let axis = unit(axis)?;
    let along = unit(sub(axis, scaled(normal, dot(axis, normal))))?;
    if dot(along, axis).abs() <= 1e-6 {
        return None;
    }
    let across = unit(cross(normal, along))?;
    checked(PlaneLine {
        point: onto_plane(through, origin, normal),
        along,
        across,
    })
}

/// Which of `points` is nearest to `at`, of those closer than `reach`; the first of equals.
#[must_use]
pub fn nearest_within(
    points: impl IntoIterator<Item = [f64; 3]>,
    at: [f64; 3],
    reach: f64,
) -> Option<usize> {
    points
        .into_iter()
        .map(|p| length(sub(p, at)))
        .enumerate()
        .filter(|(_, d)| *d < reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The side of the line through `point`, square to `across`, that `at` lies on: `1.0` on the side
/// `across` points to (and on the line), else `-1.0`.
#[must_use]
pub fn side_of(at: [f64; 3], point: [f64; 3], across: [f64; 3]) -> f64 {
    if dot(sub(at, point), across) < 0.0 {
        -1.0
    } else {
        1.0
    }
}

/// [`side_of`] for a line that `at` may lie on, and whether that side is the negative one. The
/// positive side is the one `positive` points to (the one `across` points to where it points to
/// neither). Within `tol` of the line `at` has no side of its own, and `negative` tells it.
#[must_use]
pub fn side_of_or(
    at: [f64; 3],
    point: [f64; 3],
    across: [f64; 3],
    positive: [f64; 3],
    negative: bool,
    tol: f64,
) -> (f64, bool) {
    let up = side_of(positive, [0.0; 3], across);
    if dot(sub(at, point), across).abs() > tol {
        let side = side_of(at, point, across);
        (side, side * up < 0.0)
    } else {
        (if negative { -up } else { up }, negative)
    }
}

/// Whether two lines with unit directions `a` and `b` cross: not parallel, the sine of the angle
/// between them at least `1e-6`.
#[must_use]
pub fn directions_cross(a: [f64; 3], b: [f64; 3]) -> bool {
    length(cross(a, b)) >= 1e-6
}

/// Whether the directions `a` and `b` differ by more than rounding: the squared length of their
/// difference above `1e-18` (a mirrored hole's drill against the one it was drawn with).
#[must_use]
pub fn directions_differ(a: [f64; 3], b: [f64; 3]) -> bool {
    let d = sub(a, b);
    dot(d, d) > 1e-18
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An edge across a plate's top (z = 10) drawn 2 mm above it is taken onto the top: its middle
    /// at z = 10, along X, across it +Y (the top's normal +Z crossed with X).
    #[test]
    fn an_edge_is_taken_onto_the_face_and_its_across_follows_the_normal() {
        let l = edge_on_plane(
            [0.0, 5.0, 12.0],
            [10.0, 5.0, 12.0],
            [0.0, 0.0, 10.0],
            [0.0, 0.0, 1.0],
        )
        .unwrap();
        assert_eq!(l.point, [5.0, 5.0, 10.0]);
        assert_eq!(l.along, [1.0, 0.0, 0.0]);
        assert_eq!(l.across, [0.0, 1.0, 0.0]);
        assert_eq!(side_of([3.0, 9.0, 10.0], l.point, l.across), 1.0);
        assert_eq!(side_of([3.0, 1.0, 10.0], l.point, l.across), -1.0);
    }

    /// An edge or an axis square to the face gives no line, and the Z axis on a top face is one.
    /// A NaN or infinite point or direction makes no line: `unit` passes a NaN length, so both
    /// constructors returned a line of NaNs (#34880 review). Finite inputs still make one.
    /// The nearest point within the reach is taken, not the first; one at the reach is not within.
    #[test]
    fn the_nearest_point_within_the_reach_is_found() {
        let points = [
            [5.0, 0.0, 0.0],
            [0.0, 0.5, 0.0],
            [0.0, 0.0, 0.25],
            [0.0, 0.0, -0.25],
        ];
        assert_eq!(nearest_within(points, [0.0; 3], 1.0), Some(2));
        assert_eq!(nearest_within(points, [0.0; 3], 0.25), None);
        assert_eq!(nearest_within(points, [f64::NAN, 0.0, 0.0], 1.0), None);
        assert_eq!(nearest_within([], [0.0; 3], 1.0), None);
    }

    #[test]
    fn a_non_finite_input_makes_no_line() {
        let (o, n) = ([0.0; 3], [0.0, 0.0, 1.0]);
        assert!(edge_on_plane([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], o, n).is_none());
        assert!(edge_on_plane(o, [f64::INFINITY, 0.0, 0.0], o, n).is_none());
        assert!(edge_on_plane(o, [1.0, 0.0, 0.0], o, [0.0, f64::NAN, 1.0]).is_none());
        assert!(axis_on_plane(o, [f64::NAN, 1.0, 0.0], o, n).is_none());
        assert!(axis_on_plane([0.0, f64::NAN, 0.0], [1.0, 0.0, 0.0], o, n).is_none());
        assert!(edge_on_plane(o, [1.0, 0.0, 0.0], o, n).is_some());
        assert!(axis_on_plane(o, [1.0, 0.0, 0.0], o, n).is_some());
    }

    #[test]
    fn a_line_square_to_the_face_is_refused() {
        let (o, n) = ([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]);
        assert!(edge_on_plane([1.0, 1.0, 0.0], [1.0, 1.0, 10.0], o, n).is_none());
        assert!(axis_on_plane([0.0; 3], [0.0, 0.0, 1.0], o, n).is_none());
        let x = axis_on_plane([0.0; 3], [1.0, 0.0, 0.0], o, n).unwrap();
        assert_eq!(
            (x.point, x.along, x.across),
            ([0.0, 0.0, 10.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
        );
    }

    /// The length of an axis' direction does not matter: along X at 1e-8 and at 1e8 it lies on a
    /// face as at 1, and one 1e-7 off the normal is square to the face at each of the three.
    #[test]
    fn an_axis_of_any_length_lies_on_the_face_or_is_square_to_it() {
        let (o, n) = ([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]);
        for by in [1e-8, 1.0, 1e8] {
            let l = axis_on_plane([0.0; 3], [by, 0.0, 0.0], o, n).unwrap();
            assert_eq!(l.along, [1.0, 0.0, 0.0], "{by}");
            assert!(
                axis_on_plane([0.0; 3], [1e-7 * by, 0.0, by], o, n).is_none(),
                "{by}"
            );
        }
    }

    /// A point on a line takes the side it is said to be on, the positive or the negative one,
    /// whichever way `across` runs; one off the line keeps its own, whatever is said, and tells
    /// which it is.
    #[test]
    fn a_point_on_the_line_takes_the_side_it_is_told() {
        let all = [1.0; 3];
        for across in [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]] {
            for negative in [false, true] {
                let side = |x: f64| {
                    let (side, negative) =
                        side_of_or([x, 5.0, 0.0], [0.0; 3], across, all, negative, 1e-9);
                    (side * across[0], negative)
                };
                let told = if negative { (-1.0, true) } else { (1.0, false) };
                assert_eq!((side(0.0), side(-1e-12)), (told, told), "{across:?}");
                let own = ((1.0, false), (-1.0, true));
                assert_eq!((side(3.0), side(-3.0)), own, "{across:?} {negative}");
            }
        }
    }

    /// Two edges along X and Y cross; two along X do not; a drill turned over differs from itself.
    #[test]
    fn crossing_and_differing_directions() {
        assert!(directions_cross([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
        assert!(!directions_cross([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]));
        assert!(directions_differ([0.0, 0.0, -1.0], [0.0, 0.0, 1.0]));
        assert!(!directions_differ([0.0, 0.0, -1.0], [0.0, 0.0, -1.0]));
    }
}
