//! Points and directions as `[x, y, z]`.

/// Matching two independently constructed edge loci includes both bodies' geometric
/// uncertainty and floating point error in a rigid transform. The absolute floor is
/// in mm; 64 epsilons covers the transform and inverse at the coordinate scale.
#[must_use]
pub fn copied_edge_tolerance(source: f64, target: f64, size: f64, point: [f64; 3]) -> f64 {
    (source + target + 64.0 * f64::EPSILON * size.max(max_dimension(point))).max(1e-6)
}

/// How far off a copied blend's pick or edge may be: 1% of the blend's smallest `size` (a pitch
/// typed with rounding), and no more than 1% of `apart`, how much farther from the pick the next
/// edge is, so a large blend never reaches a neighbour. Never less than `floor`, the
/// [`copied_edge_tolerance`].
#[must_use]
pub fn copied_blend_tolerance(floor: f64, size: f64, apart: f64) -> f64 {
    floor.max(0.01 * size.min(apart))
}

/// Whether `at` is within `tolerance` of an end of the edge from `a` to `b`. An edge whose ends
/// meet is closed and has no end to be at.
#[must_use]
pub fn is_at_an_end([a, b]: [[f64; 3]; 2], at: [f64; 3], tolerance: f64) -> bool {
    let apart = |p, q| length(sub(p, q));
    apart(a, b) > tolerance && (apart(at, a) <= tolerance || apart(at, b) <= tolerance)
}

/// The endless curve a straight or circular edge runs on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgeCarrier {
    /// The straight line through two points.
    Line([[f64; 3]; 2]),
    /// A circle: its centre, another point on its axis and its radius.
    Circle {
        /// Its centre.
        centre: [f64; 3],
        /// Another point on its axis.
        on_axis: [f64; 3],
        /// Its radius.
        radius: f64,
    },
}

impl EdgeCarrier {
    /// The same curve with its points moved by `f`, a rigid motion or a mirror.
    #[must_use]
    pub fn moved(self, f: impl Fn([f64; 3]) -> [f64; 3]) -> Self {
        match self {
            Self::Line([a, b]) => Self::Line([f(a), f(b)]),
            Self::Circle {
                centre,
                on_axis,
                radius,
            } => Self::Circle {
                centre: f(centre),
                on_axis: f(on_axis),
                radius,
            },
        }
    }
}

/// Whether the point `at` of a copied edge lies inside that edge, not at one of its `ends`, and the
/// edge runs on the same curve as the source edge moved onto it: for straight edges one line, run
/// either way; for circles one centre, axis line and radius. The two edges may differ in length.
/// An edge whose ends meet is closed and has no end to be at.
#[must_use]
pub fn copy_is_inside_the_same_carrier(
    source: EdgeCarrier,
    copy: EdgeCarrier,
    [a, b]: [[f64; 3]; 2],
    at: [f64; 3],
    tolerance: f64,
) -> bool {
    let apart = |p, q| length(sub(p, q));
    if is_at_an_end([a, b], at, tolerance) {
        return false;
    }
    match (source, copy) {
        (EdgeCarrier::Line([s0, s1]), EdgeCarrier::Line([c0, c1])) => {
            let (Some(s), Some(c)) = (unit(sub(s1, s0)), unit(sub(c1, c0))) else {
                return false;
            };
            let reach = apart(s0, s1).max(apart(c0, c1));
            length(cross(s, c)) * reach <= tolerance && length(cross(sub(at, s0), s)) <= tolerance
        }
        (
            EdgeCarrier::Circle {
                centre: s0,
                on_axis: s1,
                radius: sr,
            },
            EdgeCarrier::Circle {
                centre: c0,
                on_axis: c1,
                radius: cr,
            },
        ) => {
            let (Some(s), Some(c)) = (unit(sub(s1, s0)), unit(sub(c1, c0))) else {
                return false;
            };
            apart(s0, c0) <= tolerance
                && (sr - cr).abs() <= tolerance
                && length(cross(s, c)) * sr.max(cr) <= tolerance
        }
        _ => false,
    }
}

/// Whether the straight edges among `edges` run in two directions or more, at least about 6 degrees
/// apart. A copy whose straight edges all lie on the moved source's lines is then in its place:
/// along one direction alone it could have slid.
#[must_use]
pub fn straight_edges_fix_the_place(edges: impl IntoIterator<Item = EdgeCarrier>) -> bool {
    /// The sine of the least angle between two directions that count as two.
    const APART: f64 = 0.1;
    let mut directions: Vec<[f64; 3]> = Vec::new();
    for edge in edges {
        let EdgeCarrier::Line([a, b]) = edge else {
            continue;
        };
        let Some(d) = unit(sub(b, a)) else {
            continue;
        };
        if directions.iter().any(|e| length(cross(*e, d)) > APART) {
            return true;
        }
        directions.push(d);
    }
    false
}

#[cfg(test)]
mod edge_carrier_tests {
    use super::{EdgeCarrier, copy_is_inside_the_same_carrier};

    #[test]
    fn straight_edges_fix_a_place_only_where_they_run_in_two_directions() {
        let fix =
            |edges: &[EdgeCarrier]| super::straight_edges_fix_the_place(edges.iter().copied());
        let line = |to: [f64; 3]| {
            EdgeCarrier::Line([[1.0, 2.0, 3.0], [1.0 + to[0], 2.0 + to[1], 3.0 + to[2]]])
        };
        let round = EdgeCarrier::Circle {
            centre: [0.0; 3],
            on_axis: [0.0, 0.0, 1.0],
            radius: 2.0,
        };
        assert!(!fix(&[]) && !fix(&[round, round]) && !fix(&[line([5.0, 0.0, 0.0]), round]));
        // The two sides of a slot with round ends, run either way.
        assert!(!fix(&[
            line([5.0, 0.0, 0.0]),
            round,
            line([-7.0, 0.0, 0.0])
        ]));
        // About 4 degrees to either side of the first: they are 8 apart, in any order.
        let fan = [[1.0, 0.0, 0.0], [1.0, 0.07, 0.0], [1.0, -0.07, 0.0]].map(line);
        assert!(fix(&fan) && fix(&[fan[1], fan[0], fan[2]]) && !fix(&fan[..2]));
        // About 3 degrees apart is still one direction, a right angle is two.
        assert!(!fix(&[line([1.0, 0.0, 0.0]), line([1.0, 0.05, 0.0])]));
        assert!(fix(&[
            line([5.0, 0.0, 0.0]),
            round,
            line([-7.0, 0.0, 0.0]),
            line([0.0, 4.0, 0.0])
        ]));
    }

    #[test]
    fn a_copied_blend_may_be_off_by_a_small_part_of_itself_and_of_the_way_to_the_next_edge() {
        let t = super::copied_blend_tolerance;
        assert_eq!(t(1e-6, 0.5, 5.0), 0.01 * 0.5);
        // A large round beside a near edge is held to the edge.
        assert_eq!(t(1e-6, 100.0, 0.3), 0.01 * 0.3);
        assert_eq!(t(1e-6, 0.5, 0.0), 1e-6);
    }

    #[test]
    fn a_line_of_another_length_matches_inside_its_ends_only() {
        let source = EdgeCarrier::Line([[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]]);
        let ends = [[0.0, 14.0, 0.0], [0.0, 0.0, 0.0]];
        let copy = EdgeCarrier::Line(ends);
        let t = 1e-6;
        assert!(copy_is_inside_the_same_carrier(
            source,
            copy,
            ends,
            [0.0, 5.0, 0.0],
            t
        ));
        assert!(!copy_is_inside_the_same_carrier(
            source,
            copy,
            ends,
            [0.0, 14.0, 0.0],
            t
        ));
        // A parallel line beside it, and a line across it.
        assert!(!copy_is_inside_the_same_carrier(
            source,
            copy,
            ends,
            [0.5, 5.0, 0.0],
            t
        ));
        let across = EdgeCarrier::Line([[-5.0, 5.0, 0.0], [5.0, 5.0, 0.0]]);
        assert!(!copy_is_inside_the_same_carrier(
            source,
            across,
            ends,
            [0.0, 5.0, 0.0],
            t
        ));
    }

    #[test]
    fn a_circle_matches_by_centre_axis_line_and_radius() {
        let circle = |x: f64, z: f64, radius: f64| EdgeCarrier::Circle {
            centre: [x, 0.0, 0.0],
            on_axis: [x, 0.0, z],
            radius,
        };
        let ends = [[0.0, 4.0, 0.0], [0.0, -4.0, 0.0]];
        let at = [-4.0, 0.0, 0.0];
        let t = 1e-6;
        let source = circle(0.0, 1.0, 4.0);
        assert!(copy_is_inside_the_same_carrier(
            source,
            circle(0.0, -1.0, 4.0),
            ends,
            at,
            t
        ));
        assert!(!copy_is_inside_the_same_carrier(
            source,
            circle(0.1, 1.0, 4.0),
            ends,
            at,
            t
        ));
        assert!(!copy_is_inside_the_same_carrier(
            source,
            circle(0.0, 1.0, 4.1),
            ends,
            at,
            t
        ));
        assert!(!copy_is_inside_the_same_carrier(
            source, source, ends, ends[0], t
        ));
        // A closed circle's seam is no end.
        assert!(copy_is_inside_the_same_carrier(
            source,
            source,
            [ends[0]; 2],
            ends[0],
            t
        ));
    }
}

/// `a - b`, component by component.
#[must_use]
#[inline]
pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `a + b`, component by component.
#[must_use]
#[inline]
pub(crate) fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// The dot product, summed x, y, z in that order.
#[must_use]
#[inline]
pub fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] * b[0]) + (a[1] * b[1]) + (a[2] * b[2])
}

/// `a · (b × c)`: the signed volume of the box the three span.
#[must_use]
#[inline]
pub fn triple_product(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    a[0] * ((b[1] * c[2]) - (b[2] * c[1]))
        + a[1] * ((b[2] * c[0]) - (b[0] * c[2]))
        + a[2] * ((b[0] * c[1]) - (b[1] * c[0]))
}

/// How far `point` lies along `direction` from `origin`: `(point - origin) · direction` (the
/// distance itself for a unit `direction`).
#[must_use]
#[inline]
pub fn distance_along(point: [f64; 3], origin: [f64; 3], direction: [f64; 3]) -> f64 {
    dot(sub(point, origin), direction)
}

/// Squared length, summed x, y, z in that order.
#[must_use]
#[inline]
pub fn length_squared(v: [f64; 3]) -> f64 {
    (v[0] * v[0]) + (v[1] * v[1]) + (v[2] * v[2])
}

/// The largest absolute coordinate.
#[must_use]
#[inline]
pub fn max_dimension(v: [f64; 3]) -> f64 {
    let mut d = if v[0].abs() > v[1].abs() {
        v[0].abs()
    } else {
        v[1].abs()
    };
    if v[2].abs() > d {
        d = v[2].abs();
    }
    d
}

/// The cross product `a × b`.
#[must_use]
#[inline]
pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        (a[1] * b[2]) - (a[2] * b[1]),
        (a[2] * b[0]) - (a[0] * b[2]),
        (a[0] * b[1]) - (a[1] * b[0]),
    ]
}

/// `v * d`, component by component.
#[must_use]
#[inline]
pub fn scaled(v: [f64; 3], d: f64) -> [f64; 3] {
    [v[0] * d, v[1] * d, v[2] * d]
}

/// A squared length within this of zero is no length: [`unit`] refuses it.
pub const EFF_ZERO_SQ: f64 = 1.0e-24;

/// The square root, with every input not above zero giving `0.0`.
#[must_use]
#[inline]
pub fn non_negative_sqrt(x: f64) -> f64 {
    if x <= 0.0 { 0.0 } else { crate::det::sqrt(x) }
}

/// How far `p` is from the axis-aligned box `lo`..`hi` (0 inside or on it), less `margin` for the
/// box's own rounding and never below 0: a lower bound on the distance from `p` to anything the box
/// encloses, for skipping what cannot be nearer than a candidate found so far.
#[must_use]
pub fn box_distance_lower_bound(lo: [f64; 3], hi: [f64; 3], p: [f64; 3], margin: f64) -> f64 {
    let mut sum = 0.0;
    for ((lo, hi), p) in lo.iter().zip(&hi).zip(&p) {
        let gap = (lo - p).max(p - hi).max(0.0);
        sum += gap * gap;
    }
    (non_negative_sqrt(sum) - margin).max(0.0)
}

#[cfg(test)]
mod box_distance_tests {
    use super::box_distance_lower_bound;

    #[test]
    fn copied_edges_include_both_fit_errors_and_coordinate_roundoff() {
        let t = super::copied_edge_tolerance(2e-5, 3e-5, 10.0, [100000.0, 0.0, 0.0]);
        let expected = 5e-5 + 64.0 * f64::EPSILON * 100000.0;
        assert!((t - expected).abs() < 1e-19);
        assert!(t > 5e-5 && t < 0.05); // accepts fit uncertainty, rejects a 0.05 mm missed slot
        assert_eq!(super::copied_edge_tolerance(0.0, 0.0, 1.0, [0.0; 3]), 1e-6);
        let far = super::copied_edge_tolerance(0.0, 0.0, 10.0, [1e12, 0.0, 0.0]);
        assert_eq!(far, 64.0 * f64::EPSILON * 1e12);
    }

    #[test]
    fn a_box_distance_is_zero_inside_and_the_corner_gap_outside_less_the_margin() {
        let (lo, hi) = ([0.0, 0.0, 0.0], [2.0, 2.0, 2.0]);
        assert_eq!(box_distance_lower_bound(lo, hi, [1.0, 1.0, 1.0], 1e-9), 0.0);
        assert_eq!(box_distance_lower_bound(lo, hi, [2.0, 1.0, 1.0], 1e-9), 0.0);
        assert_eq!(box_distance_lower_bound(lo, hi, [5.0, 1.0, 1.0], 0.0), 3.0);
        // Past a corner: the gaps on each axis, 3 and 4, make 5.
        assert_eq!(box_distance_lower_bound(lo, hi, [5.0, 6.0, 1.0], 0.0), 5.0);
        assert_eq!(box_distance_lower_bound(lo, hi, [5.0, 6.0, 1.0], 0.5), 4.5);
        // A margin larger than the gap never makes a negative distance.
        assert_eq!(box_distance_lower_bound(lo, hi, [2.1, 1.0, 1.0], 1.0), 0.0);
    }
}

/// `v` divided by `sqrt(len_sq)`, its squared length; `v` itself when that is already 1 to within
/// [`EFF_ZERO_SQ`].
#[inline]
fn unit_of_nonzero(v: [f64; 3], len_sq: f64) -> [f64; 3] {
    if (len_sq - 1.0).abs() > EFF_ZERO_SQ {
        let len = non_negative_sqrt(len_sq);
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        v
    }
}

/// `v` made unit; `None` for a squared length below [`EFF_ZERO_SQ`].
#[must_use]
pub fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let len_sq = length_squared(v);
    if len_sq < EFF_ZERO_SQ {
        return None;
    }
    Some(unit_of_nonzero(v, len_sq))
}

/// `v`'s length and its unit, however large or small `v` is: it is scaled by its largest
/// coordinate first. `None` for a vector that is zero or not finite.
#[must_use]
pub fn length_and_unit(v: [f64; 3]) -> Option<(f64, [f64; 3])> {
    let finite = v[0].is_finite() && v[1].is_finite() && v[2].is_finite();
    let scale = max_dimension(v);
    if !(finite && scale > 0.0) {
        return None;
    }
    let scaled = [v[0] / scale, v[1] / scale, v[2] / scale];
    let len_sq = length_squared(scaled);
    Some((
        scale * non_negative_sqrt(len_sq),
        unit_of_nonzero(scaled, len_sq),
    ))
}

/// The length, `sqrt` of [`length_squared`] (no scaling: see [`length_and_unit`] for that).
#[must_use]
#[inline]
pub fn length(v: [f64; 3]) -> f64 {
    non_negative_sqrt(length_squared(v))
}

/// The cosine of the angle between directions `a` and `b`: the dot product of their units
/// ([`length_and_unit`]). `None` for a `min_length` that is negative or not finite, a direction
/// that is not finite or no longer than `min_length`, or a cosine that is not finite.
#[must_use]
pub fn direction_cosine(a: [f64; 3], b: [f64; 3], min_length: f64) -> Option<f64> {
    if !min_length.is_finite() || min_length < 0.0 {
        return None;
    }
    let (la, a) = length_and_unit(a)?;
    let (lb, b) = length_and_unit(b)?;
    if !la.is_finite() || !lb.is_finite() || la <= min_length || lb <= min_length {
        return None;
    }
    let cosine = dot(a, b);
    cosine.is_finite().then_some(cosine)
}

/// Whether two 3D directions agree within cosine threshold `min_cos` (`a·b >= min_cos`, or
/// `|a·b| >= min_cos` when `unsigned` is true).
#[must_use]
pub fn directions_aligned(a: [f64; 3], b: [f64; 3], min_cos: f64, unsigned: bool) -> bool {
    let d = dot(a, b);
    let score = if unsigned { d.abs() } else { d };
    score >= min_cos
}

/// The largest distance from `p` to a point of the box `[lo, hi]` (`lo <= hi` on each axis): the
/// distance to the farthest of its eight corners, which on each axis is the bound farther from
/// `p`.
#[must_use]
pub fn box_far_distance(lo: [f64; 3], hi: [f64; 3], p: [f64; 3]) -> f64 {
    let far = |lo: f64, hi: f64, x: f64| {
        if (x - lo).abs() >= (hi - x).abs() {
            x - lo
        } else {
            hi - x
        }
    };
    length([
        far(lo[0], hi[0], p[0]),
        far(lo[1], hi[1], p[1]),
        far(lo[2], hi[2], p[2]),
    ])
}

/// The largest distance from `p` to a point of the box with opposite corners `a` and `b` (each
/// axis's two coordinates taken in either order): [`box_far_distance`]. `None` for a coordinate
/// that is not finite.
#[must_use]
pub fn box_max_distance_to_point(a: [f64; 3], b: [f64; 3], p: [f64; 3]) -> Option<f64> {
    let finite = |v: [f64; 3]| v[0].is_finite() && v[1].is_finite() && v[2].is_finite();
    if !finite(a) || !finite(b) || !finite(p) {
        return None;
    }
    let order = |a: f64, b: f64| if a > b { (b, a) } else { (a, b) };
    let ((x0, x1), (y0, y1), (z0, z1)) = (order(a[0], b[0]), order(a[1], b[1]), order(a[2], b[2]));
    Some(box_far_distance([x0, y0, z0], [x1, y1, z1], p))
}

/// `v` made unit, or `[0, 0, 1]` for a squared length below [`EFF_ZERO_SQ`].
#[must_use]
pub fn unit_or_z(v: [f64; 3]) -> [f64; 3] {
    unit(v).unwrap_or([0.0, 0.0, 1.0])
}

/// Why [`unit_ortho_vectors`] refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrthoRefused {
    /// The vector's squared length is below [`EFF_ZERO_SQ`].
    NoLength,
    /// No perpendicular was found (a vector whose square overflows).
    NoPerpendicular,
}

/// An orthonormal frame `[x, y, z]` with `x` along `v`: `y` in the plane of `v` and `y_reference`
/// (on its side) when that is given and not parallel to `v`, else perpendicular to `x` trying
/// `(0, 1, 0)` then `(0, 0, 1)`; `z = x × y`.
///
/// # Errors
/// [`OrthoRefused`]: `v` of no length, or no perpendicular found.
pub fn unit_ortho_vectors(
    v: [f64; 3],
    y_reference: Option<[f64; 3]>,
) -> Result<[[f64; 3]; 3], OrthoRefused> {
    let x_axis = unit(v).ok_or(OrthoRefused::NoLength)?;
    if let Some(y_ref) = y_reference {
        let z_axis = cross(x_axis, y_ref);
        let len_sq = length_squared(z_axis);
        if len_sq > EFF_ZERO_SQ {
            let z_axis = unit_or_z(z_axis);
            let y_axis = unit_or_z(cross(z_axis, x_axis));
            return Ok([x_axis, y_axis, z_axis]);
        }
    }
    let mut z_axis = cross(x_axis, [0.0, 1.0, 0.0]);
    let len_sq = length_squared(z_axis);
    if len_sq < EFF_ZERO_SQ {
        z_axis = cross(x_axis, [0.0, 0.0, 1.0]);
        if length_squared(z_axis) < EFF_ZERO_SQ {
            return Err(OrthoRefused::NoPerpendicular);
        }
    }
    let z_axis = unit_or_z(z_axis);
    let y_axis = unit_or_z(cross(z_axis, x_axis));
    Ok([x_axis, y_axis, z_axis])
}

/// The signed angle in radians about the unit `normal`, from the unit `start` to the unit `end`
/// (both square to `normal`, to 1e-9), in `(-PI, PI]`: a half turn is `PI`. `None` for inputs that
/// are not unit or not square to the normal.
#[must_use]
pub fn signed_unit_angle(normal: [f64; 3], start: [f64; 3], end: [f64; 3]) -> Option<f64> {
    if ![normal, start, end]
        .iter()
        .all(|v| (length_squared(*v) - 1.0).abs() <= 1e-9)
        || dot(normal, start).abs() > 1e-9
        || dot(normal, end).abs() > 1e-9
    {
        return None;
    }
    let sin = dot(normal, cross(start, end));
    let cos = dot(start, end).clamp(-1.0, 1.0);
    Some(if cos < 0.0 && sin.abs() < 1e-12 {
        core::f64::consts::PI
    } else {
        crate::det::atan2(sin, cos)
    })
}

/// Arc cosine clamped to `0` / `PI` for arguments outside `(-1, 1)`.
#[must_use]
pub fn clamped_acos(x: f64) -> f64 {
    if x >= 1.0 {
        return 0.0;
    }
    if x <= -1.0 {
        return core::f64::consts::PI;
    }
    crate::det::acos(x)
}

/// Arc sine clamped to `±PI/2` for arguments outside `(-1, 1)`.
#[must_use]
pub fn clamped_asin(x: f64) -> f64 {
    if x >= 1.0 {
        return core::f64::consts::PI / 2.0;
    }
    if x <= -1.0 {
        return -core::f64::consts::PI / 2.0;
    }
    crate::det::asin(x)
}

/// The angle between `a` and `o` in `[0, PI]`, by the arc cosine of their cosine, or for near
/// parallel vectors (cosine squared at least 0.81) the arc sine of their sine. `zero_sq` is the
/// caller's tolerance: a vector whose squared length is within it of zero has no direction
/// (`None`). A kernel passes its own tolerance context's squared zero.
#[must_use]
pub fn angle_between(a: [f64; 3], o: [f64; 3], zero_sq: f64) -> Option<f64> {
    let v1_len_sq = length_squared(a);
    let v2_len_sq = length_squared(o);
    if v1_len_sq.abs() <= zero_sq || v2_len_sq.abs() <= zero_sq {
        return None;
    }
    let dot_prep = dot(a, o);
    let dot_sign = if dot_prep < 0.0 { -1.0 } else { 1.0 };
    let dot_squared = (dot_prep * dot_prep) / v1_len_sq / v2_len_sq;
    let cosine = dot_sign * non_negative_sqrt(dot_squared);
    Some(if dot_squared < 0.81 {
        clamped_acos(cosine)
    } else {
        let crs = cross(a, o);
        let crs_norm = length_squared(crs);
        let mag = non_negative_sqrt(crs_norm / v1_len_sq / v2_len_sq);
        if cosine < 0.0 {
            core::f64::consts::PI - clamped_asin(mag)
        } else {
            clamped_asin(mag)
        }
    })
}

/// Whether `a` and `o` are parallel to within `ang_tol_deg` degrees either way, and whether they
/// point against each other (`Some(true)` past a right angle, `None` when either has no length).
/// `zero_sq` as for [`angle_between`]; an angle it cannot give counts as 0.
#[must_use]
pub fn parallel_sense(
    a: [f64; 3],
    o: [f64; 3],
    ang_tol_deg: f64,
    zero_sq: f64,
) -> (bool, Option<bool>) {
    let mut parallel = false;
    let mut anti = None;
    if length_squared(a) > EFF_ZERO_SQ && length_squared(o) > EFF_ZERO_SQ {
        let mut ang = angle_between(a, o, zero_sq).unwrap_or(0.0);
        if ang > core::f64::consts::PI / 2.0 {
            ang = core::f64::consts::PI - ang;
            anti = Some(true);
        } else {
            anti = Some(false);
        }
        if ang < ang_tol_deg * (core::f64::consts::PI / 180.0) {
            parallel = true;
        }
    }
    (parallel, anti)
}

/// Whether `dir` is parallel (either way) or square to at least one of `normals`, each to within
/// `tol` radians: its angle to the normal is within `tol` of 0, of a right angle or of a half
/// turn. `false` for no normals, or for a `dir` (or the normal) of no length, by
/// [`angle_between`] with a squared zero of `1e-24`.
#[must_use]
pub fn square_or_parallel_to_any(dir: [f64; 3], normals: &[[f64; 3]], tol: f64) -> bool {
    use core::f64::consts::{FRAC_PI_2, PI};
    normals.iter().any(|&n| {
        angle_between(dir, n, 1e-24)
            .is_some_and(|a| a <= tol || a >= PI - tol || (a - FRAC_PI_2).abs() <= tol)
    })
}

/// `v` with the sense of `like`: itself, or reversed when they point against each other. `None`
/// for numbers that are not finite or either of no length. `zero_sq` as for [`angle_between`].
#[must_use]
pub fn with_sense_of(v: [f64; 3], like: [f64; 3], zero_sq: f64) -> Option<[f64; 3]> {
    let finite = |v: [f64; 3]| v[0].is_finite() && v[1].is_finite() && v[2].is_finite();
    if !finite(v) || !finite(like) {
        return None;
    }
    if length_squared(v) <= EFF_ZERO_SQ || length_squared(like) <= EFF_ZERO_SQ {
        return None;
    }
    let scale = |v: [f64; 3]| scaled(v, 1.0 / v[0].abs().max(v[1].abs()).max(v[2].abs()));
    let anti = parallel_sense(scale(v), scale(like), 0.0, zero_sq).1?;
    Some(if anti { [-v[0], -v[1], -v[2]] } else { v })
}

/// Reusable conservative spatial index of exact enclosing boxes. Missing or invalid
/// boxes are always candidates. Indices refer to the original input order.
#[derive(Debug)]
pub struct BoxIndex {
    root: Option<Box<BoxNode>>,
    unbounded: Vec<usize>,
}

#[derive(Debug)]
struct BoxNode {
    lo: [f64; 3],
    hi: [f64; 3],
    children: Option<(Box<BoxNode>, Box<BoxNode>)>,
    edge: usize,
}

impl BoxIndex {
    /// Build once for an immutable set of boxes in O(n log n) work.
    pub fn new(boxes: &[Option<([f64; 3], [f64; 3])>]) -> Self {
        let mut finite = Vec::new();
        let mut unbounded = Vec::new();
        for (i, bounds) in boxes.iter().enumerate() {
            match bounds {
                Some((lo, hi))
                    if lo
                        .iter()
                        .zip(hi)
                        .all(|(a, b)| a.is_finite() && b.is_finite() && a <= b) =>
                {
                    finite.push((i, *lo, *hi));
                }
                _ => unbounded.push(i),
            }
        }
        Self {
            root: BoxNode::build(&mut finite),
            unbounded,
        }
    }

    /// Candidates whose boxes may lie within `allowance` of `point`. Exact
    /// geometry must decide acceptance; boxes only exclude distant candidates.
    pub fn candidates(&self, point: [f64; 3], allowance: f64) -> Vec<usize> {
        let mut out = self.unbounded.clone();
        if let Some(root) = &self.root {
            root.query(point, allowance, &mut out);
        }
        out
    }
}

impl BoxNode {
    fn build(items: &mut [(usize, [f64; 3], [f64; 3])]) -> Option<Box<Self>> {
        let first = items.first()?;
        let (mut lo, mut hi) = (first.1, first.2);
        for (_, a, b) in items.iter() {
            for (l, v) in lo.iter_mut().zip(a) {
                *l = l.min(*v);
            }
            for (h, v) in hi.iter_mut().zip(b) {
                *h = h.max(*v);
            }
        }
        let edge = first.0;
        let children = if items.len() > 1 {
            // Split along the widest extent. Cycling through constant axes in a row
            // of copies partitions by edge id instead of position, leaving overlapping
            // subtrees that every copy has to rescan.
            let axis = (0..3)
                .max_by(|&a, &b| {
                    let extent = |i| hi.get(i).zip(lo.get(i)).map_or(0.0, |(h, l)| h - l);
                    extent(a).total_cmp(&extent(b))
                })
                .unwrap_or_default();
            let mid = items.len() / 2;
            items.select_nth_unstable_by(mid, |a, b| {
                let (ka, kb) = (a.1.get(axis), b.1.get(axis));
                ka.zip(kb)
                    .map_or(std::cmp::Ordering::Equal, |(x, y)| x.total_cmp(y))
                    .then(a.0.cmp(&b.0))
            });
            // Each half is built in turn, so neither needs the other borrowed.
            let left = Self::build(items.get_mut(..mid)?)?;
            let right = Self::build(items.get_mut(mid..)?)?;
            Some((left, right))
        } else {
            None
        };
        Some(Box::new(Self {
            lo,
            hi,
            children,
            edge,
        }))
    }

    fn query(&self, point: [f64; 3], allowance: f64, out: &mut Vec<usize>) {
        if box_distance_lower_bound(self.lo, self.hi, point, 1e-9) > allowance {
            return;
        }
        match &self.children {
            Some((left, right)) => {
                left.query(point, allowance, out);
                right.query(point, allowance, out);
            }
            None => out.push(self.edge),
        }
    }
}

#[cfg(test)]
mod box_index_tests {
    use super::BoxIndex;

    #[test]
    fn a_row_of_copies_is_partitioned_by_position_on_each_axis() {
        fn visits(node: &super::BoxNode, p: [f64; 3]) -> usize {
            if super::box_distance_lower_bound(node.lo, node.hi, p, 1e-9) > 0.0 {
                return 1;
            }
            1 + node
                .children
                .as_ref()
                .map_or(0, |(a, b)| visits(a, p) + visits(b, p))
        }

        for axis in 0..3 {
            let boxes: Vec<_> = (0..40)
                .map(|i| {
                    let mut lo = [0.0; 3];
                    let mut hi = [1.0; 3];
                    if let (Some(l), Some(h)) = (lo.get_mut(axis), hi.get_mut(axis)) {
                        *l += 16.0 * f64::from(i);
                        *h += 16.0 * f64::from(i);
                    }
                    Some((lo, hi))
                })
                .collect();
            let index = BoxIndex::new(&boxes);
            // Every node on a query path has at most two children. Spatial median
            // splits isolate this row in logarithmic depth, rather than scanning it.
            for (i, bounds) in boxes.iter().enumerate() {
                let (lo, hi) = bounds.unwrap();
                let p = std::array::from_fn(|j| (lo[j] + hi[j]) * 0.5);
                assert_eq!(index.candidates(p, 0.0), vec![i]);
                assert!(visits(index.root.as_ref().unwrap(), p) <= 13);
            }
        }
    }

    #[test]
    fn pruning_keeps_boundaries_and_unknown_boxes() {
        let index = BoxIndex::new(&[
            Some(([0.0; 3], [1.0; 3])),
            Some(([10.0; 3], [11.0; 3])),
            None,
            Some(([f64::NAN; 3], [1.0; 3])),
        ]);
        let mut candidates = index.candidates([2.0, 0.5, 0.5], 1.0);
        candidates.sort_unstable();
        assert_eq!(candidates, vec![0, 2, 3]);
        let mut candidates = index.candidates([10.5; 3], 0.0);
        candidates.sort_unstable();
        assert_eq!(candidates, vec![1, 2, 3]);
        assert!(BoxIndex::new(&[]).candidates([0.0; 3], 1.0).is_empty());
    }
}

/// The unit direction from `from` to `to`; `None` when they are one point (as [`unit`]) or a
/// coordinate is not finite.
#[must_use]
pub fn direction_between(from: [f64; 3], to: [f64; 3]) -> Option<[f64; 3]> {
    length_and_unit(sub(to, from)).map(|(_, u)| u)
}

/// How far a curve reaches along a unit direction, measured from the origin: its nearest and its
/// furthest point's [`dot`] with the direction, and the furthest point itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    /// The least `p · direction` over the curve.
    pub near: f64,
    /// The greatest `p · direction` over the curve.
    pub far: f64,
    /// A point of the curve where `far` is reached.
    pub at_far: [f64; 3],
}

/// The [`Reach`] of a set of points (a line's two ends, a polyline's vertices): `None` for no
/// points or a value that is not finite. Of points that reach equally far, the first is `at_far`.
#[must_use]
pub fn reach_along(points: &[[f64; 3]], direction: [f64; 3]) -> Option<Reach> {
    let mut reach: Option<Reach> = None;
    for &p in points {
        let d = dot(p, direction);
        if !d.is_finite() {
            return None;
        }
        reach = Some(match reach {
            None => Reach {
                near: d,
                far: d,
                at_far: p,
            },
            Some(r) => Reach {
                near: r.near.min(d),
                far: if d > r.far { d } else { r.far },
                at_far: if d > r.far { p } else { r.at_far },
            },
        });
    }
    reach
}

/// The exact [`Reach`] of an arc of a circle along the unit `direction`, in closed form: the arc
/// runs counter-clockwise about the unit `axis`, through `span` radians (a full turn for a whole
/// circle), on the circle of `center` and `radius`, from one of `ends` to the other through `mid`,
/// the point halfway along it. Its extremes are the circle's own (the centre plus or minus
/// `radius` along the part of `direction` square to the axis) where those lie on the arc, else its
/// ends. Which end the arc starts from is the one that, turned by `span`, lands within `tol` of
/// the other and passes `mid` halfway; `None` when neither does, or for numbers that are not
/// finite.
#[must_use]
pub fn arc_reach_along(
    center: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    span: f64,
    ends: [[f64; 3]; 2],
    mid: [f64; 3],
    direction: [f64; 3],
    tol: f64,
) -> Option<Reach> {
    if !(radius.is_finite() && radius > 0.0 && span.is_finite() && span > 0.0 && tol.is_finite()) {
        return None;
    }
    let tau = 2.0 * core::f64::consts::PI;
    // The point at angle `t` from the start direction `s` (unit, square to the axis).
    let at = |s: [f64; 3], t: f64| {
        let w = cross(axis, s);
        let (sin, cos) = crate::det::sin_cos(t);
        add(
            center,
            add(scaled(s, radius * cos), scaled(w, radius * sin)),
        )
    };
    let start_dir = |p: [f64; 3]| {
        let v = sub(p, center);
        unit(sub(v, scaled(axis, dot(v, axis))))
    };
    let close = |a: [f64; 3], b: [f64; 3]| length_squared(sub(a, b)) <= tol * tol;
    let lands = |from: [f64; 3], to: [f64; 3]| {
        start_dir(from).filter(|&s| close(at(s, span), to) && close(at(s, span / 2.0), mid))
    };
    let s = if span >= tau - 1e-12 {
        start_dir(ends[0])?
    } else {
        match lands(ends[0], ends[1]) {
            Some(s) => s,
            None => lands(ends[1], ends[0])?,
        }
    };
    let w = cross(axis, s);
    // `p(t) · d = c · d + r (cos t (s · d) + sin t (w · d))`: greatest at `atan2(w · d, s · d)`.
    let (a, b) = (dot(s, direction), dot(w, direction));
    let mut angles = vec![0.0, span.min(tau)];
    if crate::det::hypot(a, b) * radius > 0.0 {
        let top = crate::det::atan2(b, a).rem_euclid(tau);
        for t in [top, (top + core::f64::consts::PI).rem_euclid(tau)] {
            if t <= span {
                angles.push(t);
            }
        }
    }
    let points: Vec<[f64; 3]> = angles.iter().map(|&t| at(s, t)).collect();
    reach_along(&points, direction)
}

#[cfg(test)]
mod select_tests {
    use super::{Reach, arc_reach_along, direction_between, reach_along};

    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    #[test]
    fn direction_between_is_the_unit_from_one_point_to_the_other() {
        assert_eq!(
            direction_between([1.0, 2.0, 3.0], [1.0, 2.0, 7.0]),
            Some([0.0, 0.0, 1.0])
        );
        let d = direction_between([0.0, 0.0, 0.0], [-3.0, 4.0, 0.0]).unwrap_or_default();
        assert!((d[0] + 0.6).abs() < 1e-15 && (d[1] - 0.8).abs() < 1e-15 && d[2] == 0.0);
        assert_eq!(direction_between([5.0, 5.0, 5.0], [5.0, 5.0, 5.0]), None);
        assert_eq!(
            direction_between([0.0, 0.0, 0.0], [f64::NAN, 0.0, 1.0]),
            None
        );
    }

    #[test]
    fn reach_along_is_the_least_and_greatest_projection() {
        let pts = [[0.0, 0.0, 8.0], [100.0, 60.0, 8.0], [10.0, -5.0, 2.0]];
        let r = reach_along(&pts, Z).unwrap();
        assert_eq!((r.near, r.far, r.at_far), (2.0, 8.0, [0.0, 0.0, 8.0]));
        let r = reach_along(&pts, [0.0, 0.0, -1.0]).unwrap();
        assert_eq!((r.near, r.far), (-8.0, -2.0));
        assert_eq!(reach_along(&pts, X).unwrap().at_far, [100.0, 60.0, 8.0]);
        assert_eq!(reach_along(&[], X), None);
        assert_eq!(reach_along(&[[f64::INFINITY, 0.0, 0.0]], X), None);
    }

    /// A whole circle of radius 10 about +Z at the origin reaches 10 along X wherever its seam
    /// is, at (10, 0, 0); tilted 60° off its axis it reaches 10 sin 60°.
    #[test]
    fn a_whole_circle_reaches_its_radius_wherever_its_seam_lies() {
        let tau = 2.0 * core::f64::consts::PI;
        for seam in [[10.0, 0.0, 0.0], [0.0, -10.0, 0.0], [-6.0, 8.0, 0.0]] {
            let r = arc_reach_along([0.0; 3], Z, 10.0, tau, [seam, seam], seam, X, 1e-9).unwrap();
            assert!(near(r.far, 10.0) && near(r.near, -10.0), "{seam:?}: {r:?}");
            assert!(near(r.at_far[0], 10.0) && r.at_far[1].abs() < 1e-12);
        }
        let d = [3f64.sqrt() / 2.0, 0.0, 0.5];
        let r = arc_reach_along(
            [0.0, 0.0, 4.0],
            Z,
            10.0,
            tau,
            [[0.0, 10.0, 4.0]; 2],
            [0.0, -10.0, 4.0],
            d,
            1e-9,
        )
        .unwrap();
        assert!(near(r.far, 2.0 + 10.0 * 3f64.sqrt() / 2.0), "{r:?}");
        // Along the axis every point is level: centre's height.
        let r = arc_reach_along(
            [0.0, 0.0, 4.0],
            Z,
            10.0,
            tau,
            [[0.0, 10.0, 4.0]; 2],
            [0.0, -10.0, 4.0],
            Z,
            1e-9,
        )
        .unwrap();
        assert!(near(r.far, 4.0) && near(r.near, 4.0));
    }

    /// A quarter arc from (10, 0) to (0, 10) about +Z holds its extreme along (1, 1) at 45°, but
    /// not the one along -X, which is its end at x = 0; given its ends either way round, the same.
    #[test]
    fn an_arc_keeps_only_the_extremes_on_it() {
        let quarter = core::f64::consts::FRAC_PI_2;
        let ends = [[10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let half = 10.0 * 0.5f64.sqrt();
        let mid = [half, half, 0.0];
        let d = [0.5f64.sqrt(), 0.5f64.sqrt(), 0.0];
        for e in [ends, [ends[1], ends[0]]] {
            let r = arc_reach_along([0.0; 3], Z, 10.0, quarter, e, mid, d, 1e-9).unwrap();
            assert!(near(r.far, 10.0) && near(r.near, half), "{r:?}");
            let r = arc_reach_along([0.0; 3], Z, 10.0, quarter, e, mid, [-1.0, 0.0, 0.0], 1e-9)
                .unwrap();
            assert!(near(r.far, 0.0) && near(r.near, -10.0), "{r:?}");
        }
        // A half circle from (10, 0) to (-10, 0): its middle says which half. Through (0, 10) it
        // reaches 10 along +Y; through (0, -10) (the arc from (-10, 0) round to (10, 0)) only 0.
        let ends = [[10.0, 0.0, 0.0], [-10.0, 0.0, 0.0]];
        let pi = core::f64::consts::PI;
        let y = [0.0, 1.0, 0.0];
        let upper =
            arc_reach_along([0.0; 3], Z, 10.0, pi, ends, [0.0, 10.0, 0.0], y, 1e-9).unwrap();
        assert!(near(upper.far, 10.0) && near(upper.near, 0.0), "{upper:?}");
        let lower =
            arc_reach_along([0.0; 3], Z, 10.0, pi, ends, [0.0, -10.0, 0.0], y, 1e-9).unwrap();
        assert!(near(lower.far, 0.0) && near(lower.near, -10.0), "{lower:?}");
        // Ends that no turn of `span` joins: refused.
        assert_eq!(
            arc_reach_along(
                [0.0; 3],
                Z,
                10.0,
                quarter,
                [[10.0, 0.0, 0.0], [-10.0, 0.0, 0.0]],
                mid,
                X,
                1e-9
            ),
            None::<Reach>
        );
    }
}

#[cfg(test)]
mod alignment_tests {
    use super::square_or_parallel_to_any;

    const Z: [f64; 3] = [0.0, 0.0, 1.0];
    const X: [f64; 3] = [1.0, 0.0, 0.0];

    /// A direction along a panel's normal, against it or square to it is aligned; one in between
    /// is not, nor one a little past the tolerance; a direction aligned with any one normal of
    /// several is.
    #[test]
    fn a_direction_is_aligned_when_parallel_or_square_to_a_normal_and_not_when_slanted() {
        let tol = 1e-4;
        assert!(
            square_or_parallel_to_any([0.0, 0.0, 3.0], &[Z], tol),
            "parallel"
        );
        assert!(
            square_or_parallel_to_any([0.0, 0.0, -3.0], &[Z], tol),
            "against it"
        );
        assert!(
            square_or_parallel_to_any([2.0, -5.0, 0.0], &[Z], tol),
            "square to it"
        );
        assert!(
            square_or_parallel_to_any([1.0, 0.0, 5e-5], &[Z], tol),
            "within the tolerance"
        );
        assert!(
            !square_or_parallel_to_any([1.0, 0.0, 2e-4], &[Z], tol),
            "past it"
        );
        assert!(
            !square_or_parallel_to_any([1.0, 0.0, 1.0], &[Z], tol),
            "slanted"
        );
        assert!(
            !square_or_parallel_to_any([1.0, 1.0, 1.0], &[Z, X], tol),
            "slanted to both"
        );
        assert!(
            square_or_parallel_to_any([1.0, 0.0, 0.0], &[Z, X], tol),
            "aligned with one"
        );
    }

    /// No normal, or a direction with no length, is not aligned.
    #[test]
    fn nothing_is_aligned_with_no_normal_or_no_direction() {
        assert!(!square_or_parallel_to_any(Z, &[], 1e-4));
        assert!(!square_or_parallel_to_any([0.0; 3], &[Z], 1e-4));
    }
}
