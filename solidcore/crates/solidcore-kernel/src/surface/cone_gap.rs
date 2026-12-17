//! The circles, rulings and plane sections of a cone that a gap in its face closes over: a
//! countersink's end cone stretching round to where the planes across the gap meet it, as
//! [`super::cylinder_circle`] does for a cylinder.

use crate::math::{det, Vec3};

/// A cone: its apex, its unit axis (into the cone, away from the apex) and its half angle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GapCone {
    /// The apex.
    pub apex: Vec3,
    /// The unit axis, pointing into the cone.
    pub axis: Vec3,
    /// The half angle, radians.
    pub half: f64,
}

/// A rational quadratic arc: its three control points in homogeneous form `[x w, y w, z w, w]`,
/// on the knots `[0, 0, 0, 1, 1, 1]`.
pub type ConicArc = [[f64; 4]; 3];

impl GapCone {
    /// Height of `p` along the axis, from the apex.
    #[must_use]
    pub fn height(&self, p: Vec3) -> f64 {
        (p - self.apex).dot(self.axis)
    }

    /// The point of the axis level with `p`: the centre of the cone's circle through `p`.
    #[must_use]
    pub fn centre_at(&self, p: Vec3) -> Vec3 {
        self.apex + self.axis * self.height(p)
    }

    /// The cone's implicit form at `p`: zero on the double cone.
    fn implicit(&self, p: Vec3) -> f64 {
        let w = p - self.apex;
        let c = det::cos(self.half);
        det::powi(w.dot(self.axis), 2) - c * c * w.dot(w)
    }

    /// Whether `p` lies on the cone's nappe within `tol` (distance from the surface).
    #[must_use]
    pub fn on_wall(&self, p: Vec3, tol: f64) -> bool {
        let w = p - self.apex;
        let h = w.dot(self.axis);
        let off = (w - self.axis * h).length();
        h >= -tol && (off * det::cos(self.half) - h * det::sin(self.half)).abs() <= tol
    }

    /// Whether the straight edge from `a` to `b` lies on the cone: a ruling through the apex.
    #[must_use]
    pub fn ruling(&self, a: Vec3, b: Vec3, tol: f64) -> bool {
        if !(self.on_wall(a, tol) && self.on_wall(b, tol)) {
            return false;
        }
        let (wa, wb) = (a - self.apex, b - self.apex);
        let (la, lb) = (wa.length(), wb.length());
        if la <= tol || lb <= tol {
            return true;
        }
        wa.dot(wb) > 0.0 && wa.cross(wb).length() / la.max(lb) <= tol
    }

    /// Where the line `p0 + t u` meets the cone's nappe. A line grazing the cone touches it once.
    #[must_use]
    pub fn line_hits(&self, p0: Vec3, u: Vec3, tol: f64) -> Vec<Vec3> {
        let w0 = p0 - self.apex;
        let c2 = det::powi(det::cos(self.half), 2);
        let (ua, wa) = (u.dot(self.axis), w0.dot(self.axis));
        let qa = ua * ua - c2 * u.dot(u);
        let qb = 2.0 * (wa * ua - c2 * w0.dot(u));
        let qc = wa * wa - c2 * w0.dot(w0);
        let roots: Vec<f64> = if qa.abs() <= 1e-12 * u.dot(u) {
            if qb.abs() <= f64::EPSILON {
                Vec::new()
            } else {
                vec![-qc / qb]
            }
        } else {
            let disc = qb * qb - 4.0 * qa * qc;
            let scale = qb * qb + 4.0 * qa.abs() * (wa * wa + c2 * w0.dot(w0));
            // within rounding of zero either way: a double root
            let disc = if disc.abs() <= 1e-12 * scale {
                0.0
            } else {
                disc
            };
            if disc < 0.0 {
                Vec::new()
            } else if disc == 0.0 {
                // a double root (a grazing line, or one through the apex across the axis): one
                // touching point, not two
                vec![-qb / (2.0 * qa)]
            } else {
                let s = disc.sqrt();
                vec![(-qb - s) / (2.0 * qa), (-qb + s) / (2.0 * qa)]
            }
        };
        roots
            .into_iter()
            .map(|t| p0 + u * t)
            .filter(|p| {
                p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && self.on_wall(*p, tol)
            })
            .collect()
    }

    /// The centre and outward side of an edge round the cone (a circle about its axis) from `a`
    /// to `b`, from samples `pts` of the edge: where the edge was, against the new chord.
    #[must_use]
    pub fn round_side(&self, pts: &[Vec3], a: Vec3, b: Vec3, tol: f64) -> Option<(Vec3, Vec3)> {
        let h = self.height(a);
        let on = |p: Vec3| (self.height(p) - h).abs() <= tol && self.on_wall(p, tol);
        let mid = *pts.get(pts.len() / 2)?;
        (on(a) && on(b) && pts.iter().all(|p| on(*p)))
            .then(|| (self.centre_at(a), mid - (a + b) * 0.5))
    }

    /// The plane `n·x = d` where this cone meets `other`, the same cone moved across its axis (a
    /// countersink's two ends): every point as far from both apexes at the same height lies on
    /// both. `None` for cones not so placed, or one and the same cone.
    #[must_use]
    pub fn meeting(&self, other: &GapCone, tol: f64) -> Option<(Vec3, f64)> {
        let shift = other.apex - self.apex;
        let len = shift.length();
        let same = (self.half - other.half).abs() <= 1e-9
            && self.axis.dot(other.axis) >= 1.0 - 1e-12
            && shift.dot(self.axis).abs() <= tol;
        (same && len > tol).then(|| {
            let n = shift * (1.0 / len);
            (n, n.dot((self.apex + other.apex) * 0.5))
        })
    }

    /// The section of the cone by the plane through `a` and `b` with normal `n`, from `a` to
    /// `b` (both on the cone and the plane), exactly. `None` where the section between them is no
    /// single conic arc this can build (a ruling, or tangents that do not meet ahead).
    #[must_use]
    pub fn section(&self, n: Vec3, a: Vec3, b: Vec3, tol: f64) -> Option<ConicArc> {
        if self.ruling(a, b, tol) {
            return None;
        }
        let grad = |p: Vec3| {
            let w = p - self.apex;
            self.axis * (2.0 * w.dot(self.axis)) - w * (2.0 * det::powi(det::cos(self.half), 2))
        };
        conic_arc(
            |p| self.implicit(p),
            grad,
            |p, t| self.on_wall(p, t),
            n,
            a,
            b,
            tol,
        )
    }
}

/// The corners of `corners` a corner at `p` of a stretching cone can move to: those ahead of `p`
/// on the way to where the deleted face lay, on the side of the plane through `p` normal to the
/// direction to the middle of `deleted` (the deleted face's corners). A line can cross a cone
/// twice as far either way from a corner on it (a countersink's corner between them): the
/// corner goes the way the deleted face lay. All of `corners` where `deleted` is empty or none
/// lies ahead.
#[must_use]
pub fn corners_ahead(p: Vec3, corners: &[Vec3], deleted: &[Vec3]) -> Vec<Vec3> {
    let Some(&first) = deleted.first() else {
        return corners.to_vec();
    };
    let sum = deleted.iter().skip(1).fold(first, |s, x| s + *x);
    let toward = sum * (1.0 / deleted.len() as f64);
    let ahead: Vec<Vec3> = corners
        .iter()
        .copied()
        .filter(|c| (*c - p).dot(toward - p) > 0.0)
        .collect();
    if ahead.is_empty() {
        corners.to_vec()
    } else {
        ahead
    }
}

/// Whether two parametrisations of one surface at a point, with partial derivatives `(su, sv)`
/// and `(tu, tv)`, have their natural normals `su × sv` and `tu × tv` on the same side.
#[must_use]
pub fn same_natural_side(su: Vec3, sv: Vec3, tu: Vec3, tv: Vec3) -> bool {
    su.cross(sv).dot(tu.cross(tv)) > 0.0
}

/// A C1 cubic pcurve over `[t0, t1]` through samples taken at equal steps of the curve's
/// parameter: each the point's surface parameters `uv`, the surface's partial derivatives
/// `su`, `sv` there and the curve's derivative `dp`. The parameter rates solve
/// `dp = su du + sv dv` in the least squares. `None` with fewer than two samples, or where the
/// surface's derivatives are degenerate. Returns the knots and the control points.
#[must_use]
pub fn hermite_pcurve(
    samples: &[([f64; 2], Vec3, Vec3, Vec3)],
    t0: f64,
    t1: f64,
) -> Option<(Vec<f64>, Vec<[f64; 2]>)> {
    let spans = u32::try_from(samples.len().checked_sub(1)?)
        .ok()
        .filter(|n| *n > 0)?;
    let h = (t1 - t0) / f64::from(spans);
    if h.is_nan() || h <= 0.0 {
        return None;
    }
    let rated: Vec<([f64; 2], [f64; 2])> = samples
        .iter()
        .map(|(uv, su, sv, dp)| {
            let (a, b, c) = (su.dot(*su), su.dot(*sv), sv.dot(*sv));
            let det = a * c - b * b;
            if det.is_nan() || det <= f64::EPSILON * a * c {
                return None;
            }
            let (r, q) = (su.dot(*dp), sv.dot(*dp));
            Some((*uv, [(c * r - b * q) / det, (a * q - b * r) / det]))
        })
        .collect::<Option<_>>()?;
    let mut knots = vec![t0; 4];
    let mut points: Vec<[f64; 2]> = Vec::new();
    for (i, w) in rated.windows(2).enumerate() {
        let &[(p0, d0), (p1, d1)] = w else {
            return None;
        };
        if points.is_empty() {
            points.push(p0);
        }
        points.push([p0[0] + d0[0] * h / 3.0, p0[1] + d0[1] * h / 3.0]);
        points.push([p1[0] - d1[0] * h / 3.0, p1[1] - d1[1] * h / 3.0]);
        points.push(p1);
        let next = u32::try_from(i + 1).ok()?;
        if next == spans {
            knots.extend([t1; 4]);
        } else {
            knots.extend([t0 + h * f64::from(next); 3]);
        }
    }
    points
        .iter()
        .flatten()
        .all(|c| c.is_finite())
        .then_some((knots, points))
}

/// The arc of a quadric's plane section from `a` to `b` (both on the surface and on the plane
/// with normal `n`), exactly, as a rational quadratic: the surface given by its implicit form
/// `f` (zero on it), that form's gradient and a test that a point lies on it within a distance.
/// The control point is where the section's tangent lines at `a` and `b` meet, whichever way
/// along them; the arc is the one inside the triangle it makes with the chord (positive middle
/// weight), and it must cross the line from the chord's middle to the control point on the
/// surface. `None` where the section between them is no single conic arc (parallel tangents, a
/// control point on the chord, or no shoulder between the chord and the control point).
pub(crate) fn conic_arc(
    f: impl Fn(Vec3) -> f64,
    grad: impl Fn(Vec3) -> Vec3,
    on: impl Fn(Vec3, f64) -> bool,
    n: Vec3,
    a: Vec3,
    b: Vec3,
    tol: f64,
) -> Option<ConicArc> {
    let chord = b - a;
    if chord.length() <= tol {
        return None;
    }
    // The section's tangent line at p: across the plane's normal and the surface's. Its sense
    // is not taken from the chord: an end tangent of a short arc can point away from it.
    let tangent = |p: Vec3| -> Option<Vec3> {
        let t = n.cross(grad(p));
        let l = t.length();
        (l > f64::EPSILON).then(|| t * (1.0 / l))
    };
    let (ta, tb) = (tangent(a)?, tangent(b)?);
    // The control point: where the lines a + s ta and b + r tb meet (in the plane), s and r of
    // either sign.
    let m = ta.cross(tb);
    let mm = m.dot(m);
    if mm <= 1e-18 {
        return None;
    }
    let s = chord.cross(tb).dot(m) / mm;
    let r = chord.cross(ta).dot(m) / mm;
    let p1 = a + ta * s;
    if (p1 - (b + tb * r)).length() > tol * 10.0 {
        return None;
    }
    // a control point on the chord's line makes no arc
    if chord.cross(p1 - a).length() <= tol * chord.length() {
        return None;
    }
    // The shoulder: where the line from the chord's middle to the control point meets the
    // section; it fixes the middle weight.
    let mid = (a + b) * 0.5;
    let dir = p1 - mid;
    let g = |k: f64| f(mid + dir * k);
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    let (glo, ghi) = (g(lo), g(hi));
    if glo == 0.0 || ghi == 0.0 || glo.signum() == ghi.signum() {
        return None;
    }
    for _ in 0..200 {
        let k = 0.5 * (lo + hi);
        if g(k).signum() == glo.signum() {
            lo = k;
        } else {
            hi = k;
        }
    }
    let k = 0.5 * (lo + hi);
    if !(1e-9..1.0 - 1e-9).contains(&k) || !on(mid + dir * k, tol * 10.0) {
        return None;
    }
    let w = k / (1.0 - k);
    Some([
        [a.x, a.y, a.z, 1.0],
        [p1.x * w, p1.y * w, p1.z * w, w],
        [b.x, b.y, b.z, 1.0],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 45° cone opening upwards about (0, 0) from z = -4, as a chamfer round a hole of radius 4
    /// at z = 0 leaves it.
    fn countersink() -> GapCone {
        GapCone {
            apex: Vec3::new(0.0, 0.0, -4.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            half: std::f64::consts::FRAC_PI_4,
        }
    }

    #[test]
    fn a_line_meets_the_cone_where_it_crosses_and_grazes() {
        let c = countersink();
        // The top (z = 2) and a wall at y = 4 meet in a line crossing the cone at r = 6.
        let hits = c.line_hits(Vec3::new(0.0, 4.0, 2.0), Vec3::new(1.0, 0.0, 0.0), 1e-9);
        assert_eq!(hits.len(), 2, "{hits:?}");
        for h in &hits {
            assert!((h.x.abs() - 20.0_f64.sqrt()).abs() < 1e-9, "{h:?}");
        }
        // At z = 0 the wall grazes the cone's circle of radius 4.
        let graze = c.line_hits(Vec3::new(0.0, 4.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 1e-9);
        assert!(
            !graze.is_empty()
                && graze
                    .iter()
                    .all(|p| p.distance(Vec3::new(0.0, 4.0, 0.0)) < 1e-6),
            "{graze:?}"
        );
        // A line across the axis through the apex touches the nappe at the apex alone: once.
        let apex = c.line_hits(Vec3::new(-3.0, 0.0, -4.0), Vec3::new(1.0, 0.0, 0.0), 1e-9);
        assert_eq!(apex.len(), 1, "{apex:?}");
        assert!(
            apex[0].distance(Vec3::new(0.0, 0.0, -4.0)) < 1e-9,
            "{apex:?}"
        );
    }

    /// Points of a rational quadratic arc at 21 even steps.
    fn arc_points(arc: &ConicArc) -> Vec<Vec3> {
        (0..=20)
            .map(|i| {
                let t = f64::from(i) / 20.0;
                let basis = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
                let mut hom = [0.0; 4];
                for (row, bi) in arc.iter().zip(basis) {
                    for (h, x) in hom.iter_mut().zip(row) {
                        *h += bi * x;
                    }
                }
                Vec3::new(hom[0] / hom[3], hom[1] / hom[3], hom[2] / hom[3])
            })
            .collect()
    }

    /// The cone x² + y² = z² (apex at the origin, axis +z) cut by the plane z = x + 1, a
    /// parabola, from (0, -1, 1) to (4, 3, 5): the tangent at the start points away from the
    /// chord (its dot with it is -4), so a sense taken from the chord turns it the wrong way.
    #[test]
    fn an_end_tangent_pointing_away_from_the_chord_still_gives_the_arc() {
        let c = GapCone {
            apex: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            half: std::f64::consts::FRAC_PI_4,
        };
        let n = Vec3::new(-1.0, 0.0, 1.0) * (1.0 / 2.0_f64.sqrt());
        let (a, b) = (Vec3::new(0.0, -1.0, 1.0), Vec3::new(4.0, 3.0, 5.0));
        let arc = c.section(n, a, b, 1e-9).expect("a section");
        let pts = arc_points(&arc);
        assert!(arc[1][3] > 0.0, "a positive middle weight");
        for p in &pts {
            assert!(
                c.on_wall(*p, 1e-9) && (p.z - p.x - 1.0).abs() < 1e-9,
                "{p:?}"
            );
        }
        assert!(pts[0].distance(a) < 1e-12 && pts[20].distance(b) < 1e-12);
    }

    #[test]
    fn a_wall_parallel_to_the_axis_cuts_the_cone_in_an_exact_hyperbola() {
        let c = countersink();
        // The wall y = 4 from where it grazes the cone (0, 4, 0) up to the top z = 2.
        let (a, b) = (
            Vec3::new(0.0, 4.0, 0.0),
            Vec3::new(20.0_f64.sqrt(), 4.0, 2.0),
        );
        let arc = c
            .section(Vec3::new(0.0, 1.0, 0.0), a, b, 1e-9)
            .expect("a section");
        for i in 0..=20 {
            let t = f64::from(i) / 20.0;
            let basis = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
            let mut hom = [0.0; 4];
            for (row, bi) in arc.iter().zip(basis) {
                for (h, x) in hom.iter_mut().zip(row) {
                    *h += bi * x;
                }
            }
            let p = Vec3::new(hom[0] / hom[3], hom[1] / hom[3], hom[2] / hom[3]);
            assert!(c.on_wall(p, 1e-9) && (p.y - 4.0).abs() < 1e-9, "{p:?}");
        }
    }

    #[test]
    fn a_corner_moves_the_way_the_deleted_face_lay() {
        let p = Vec3::new(0.0, 0.0, 0.0);
        let (left, right) = (Vec3::new(-2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0));
        // the deleted face's corners lie on the right: the corner goes right
        let deleted = [Vec3::new(1.0, 1.0, 0.0), Vec3::new(3.0, -1.0, 0.0)];
        assert_eq!(corners_ahead(p, &[left, right], &deleted), vec![right]);
        // with no deleted corners, or none ahead, every corner stays a candidate
        assert_eq!(corners_ahead(p, &[left, right], &[]), vec![left, right]);
        let above = [Vec3::new(0.0, 5.0, 0.0)];
        assert_eq!(corners_ahead(p, &[left, right], &above), vec![left, right]);
    }

    #[test]
    fn two_countersink_ends_meet_halfway_between_them() {
        let a = countersink();
        let b = GapCone {
            apex: Vec3::new(2.5, 0.0, -4.0),
            ..a
        };
        let (n, d) = a.meeting(&b, 1e-9).expect("a meeting plane");
        assert!(
            (n.x - 1.0).abs() < 1e-12 && (d - 1.25).abs() < 1e-12,
            "{n:?} {d}"
        );
        assert!(a.meeting(&a, 1e-9).is_none());
        let tilted = GapCone {
            apex: Vec3::new(2.5, 0.0, -3.0),
            ..a
        };
        assert!(a.meeting(&tilted, 1e-9).is_none());
    }

    #[test]
    fn a_hermite_pcurve_runs_through_its_samples() {
        // The line u = t, v = 2 t on the plane z = 0 (su = x, sv = y), sampled at t = 0, 0.5, 1.
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let dp = Vec3::new(1.0, 2.0, 0.0);
        let samples = [
            ([0.0, 0.0], x, y, dp),
            ([0.5, 1.0], x, y, dp),
            ([1.0, 2.0], x, y, dp),
        ];
        let (knots, points) = hermite_pcurve(&samples, 0.0, 1.0).expect("a pcurve");
        assert_eq!(
            knots,
            vec![0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0]
        );
        assert_eq!(points.len(), 7);
        for p in &points {
            assert!((p[1] - 2.0 * p[0]).abs() < 1e-12, "{p:?}");
        }
    }
}
