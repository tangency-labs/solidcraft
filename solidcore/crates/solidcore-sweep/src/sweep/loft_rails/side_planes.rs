//! The planes a railed loft's stations keep: a side of the loft whose edge lies in one plane in
//! every section (a half body's face on its symmetry plane, a flat bottom) stays in that plane
//! between the sections when a rail lies in it.
//!
//! **Which planes ([`side_planes()`]).** A column of the sections' curves (each section's k-th
//! curve) lies in a plane when all its control points do (within [`FLAT`] of the loft's size,
//! the convention of the loft's other checks) and span it (they are not all on one line). The
//! plain loft between the sections keeps such a column in its plane: every control point of a
//! station is an affine combination of the sections' (`across_curves`, `blend`). The plane is
//! kept when one of the loft's one or two rails lies in it (its control points do): the rail
//! running in the plane says the side belongs to it (a symmetry plane, a flat the design is
//! drawn on). A side in a plane no rail runs in is left to the stations' turn, as before (a rail
//! over the far side of a half disc still sizes it about its middle). Planes whose normals are
//! within [`ANGLE`] of each other are parallel: the same plane when they stay within the
//! tolerance of each other over the whole loft (at every control point of its sections and
//! rails), else two parallel planes, each checked by the move. The kept planes run in one or two directions (parallel
//! planes count once); a loft whose planes run in three or more keeps none, as no one affine
//! move that follows the rails keeps them in general. With three or more rails the stations are
//! warped (`warp`) and keep none.
//!
//! **The move that keeps them ([`kept_map`]).** The turn of the plain station about the loft's
//! direction (`station_map`) tilts every plane through that direction unless the turn is none,
//! so it cannot keep one. Instead the station is sized separately along two ways across a line
//! `d` the kept planes run along (the loft's direction taken into the one plane, or the line
//! two crossing planes meet in), each way lying in a kept plane or along its normal: with one
//! direction of planes along the plane and along its normal, with two along each plane. Such a
//! move keeps every plane of those directions whose points it carries into it.
//! - One rail: the station is sized as the turn sizes it (the rail's distance from the
//!   station's middle over the guided point's, across the loft's direction) and carried so its
//!   guided point lands on the rail: with [`RailFit::Scale`] that size both ways, with
//!   [`RailFit::Stretch`] the sizes the turn's stretch toward the rail gives each way (its
//!   diagonal: `1 + (k - 1) u_i^2` for the stretch's unit way `u`). The guided point and its
//!   rail lie in the kept planes, so they stay; with one kept plane its normal stays its
//!   normal (the move has no shear), so a station meeting the plane square still does.
//! - Two rails: the station is carried with the guided point whose rail lies in a kept plane,
//!   and each way is sized by the rails' chord over the plain station's chord that way, leaning
//!   along `d` as the turn leans; a way neither chord runs (both guided points and both rail
//!   points in that way's plane) takes the other way's size with [`RailFit::Scale`] and is kept
//!   with [`RailFit::Stretch`], as the turn's third way.
//!
//! **When the station turns instead.** Which move a station gets is decided from the geometry
//! before either is built: the sizes the rails ask (above) and the kept planes. The guided
//! points land by construction, so the kept move is made exactly when those sizes keep every
//! kept plane, and the station is turned as before otherwise, so the kept planes are a gain
//! where they hold and never a refusal or a miss. The sizes cannot keep the planes:
//! - when a size is not positive (a rail crosses a kept plane between sections);
//! - when a way the plain chord runs less than [`SPAN`] of its length is asked to change by the
//!   rails (no size it can trust);
//! - when a kept plane's tilt or height is sized otherwise than the plane (`keeps_plane`). The
//!   move sizes a plane's heights by the size across its direction, so a plane is kept when
//!   its height above the carried rail point is that size times its height above the guided
//!   point, and when its normal has no part along the loft or across the other way that the
//!   move sizes otherwise, within its points' own tolerance over the loft's size. Planes
//!   exactly of the two directions never tilt; two kept planes almost parallel (within
//!   [`ANGLE`]) but not one plane, through one line or apart, are tilted from each other, so
//!   rails that size the station differently across and along them (a stretch toward a rail
//!   along them) turn it.
//!
//! **Two planes crossing at a hair.** Sized along two crossing planes, the move parts a chord
//! into the two ways across `d` by their dual ways, dividing by `n = e1 . (e2 x d)`, the sine
//! `s` between the planes. `n` is a dot of computed unit vectors, off by about `2 EPSILON`, so
//! the two parts (each up to the chord's length over `s`, cancelling back to the chord) carry
//! about `4 EPSILON` times the chord over `s^2` of rounding, times the larger size: with normals
//! (1, 2, 3) and (1.00001, 2, 3), `s` 2.6e-6, a chord of 2.2 lands 2.5e-5 off its rail, past
//! every tolerance. So two directions of planes are moved as two only when that rounding over
//! the longest length the move carries (the loft's size or the rails' chord) is within the
//! loft's tolerance, `4 EPSILON reach <= s^2 FLAT size` (`crosses_well`): `s` at least about
//! 9.4e-4 for a reach of the loft's size. Planes crossing closer are moved as one direction
//! (along the first plane and its normal, an orthonormal frame, whose rounding is a few
//! `EPSILON` of the lengths) and each is checked as a plane tilted from the first
//! (`keeps_plane`), so the guided points land within the slack the planes are checked to,
//! whichever move a station gets.
//!
//! What the turn refuses (a rail through the station's middle, rails coming together) is
//! refused first, by the turn, in its words.
//!
//! Upstream: none (SMLib has no loft along rails; SolidCraft's station map turned the station).

use super::Affine;
use crate::math::{Point3, Vec3};
use crate::sweep::stations::{Map, RailFit};

/// Points lie in a plane within this fraction of the loft's size (the convention of the loft's
/// collinearity check).
pub const FLAT: f64 = 1e-9;

/// Two unit vectors are parallel when the sine of the angle between them is at most this: two
/// kept planes' normals (one direction of planes, else crossing), a kept plane's normal and the
/// loft's direction (the loft runs square to the plane, which then keeps nothing).
pub const ANGLE: f64 = 1e-6;

/// The least fraction of the plain station's chord (two rails) a way has to take for the rails
/// to size the station that way: a chord nearly level along a way gives no size it can trust.
pub const SPAN: f64 = 1e-3;

/// A plane a railed loft's stations keep: a point of it and its unit normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidePlane {
    /// A point of the plane.
    pub origin: Point3,
    /// Its unit normal.
    pub normal: Vec3,
}

impl SidePlane {
    /// How far `p` is above the plane.
    fn height(&self, p: Point3) -> f64 {
        self.normal.dot(p - self.origin)
    }

    /// Whether every point of `pts` lies in the plane within `tol`.
    fn holds(&self, pts: &[Point3], tol: f64) -> bool {
        pts.iter().all(|p| self.height(*p).abs() <= tol)
    }

    /// Whether `other` is the same plane over the loft: parallel ([`ANGLE`]) and within `tol` of
    /// it at every point of `extent` (the loft's control points). The two planes' separation is
    /// affine in the point, so its largest value over the points' hull is at one of the points:
    /// two planes through one line a hair apart in angle are two planes once they part by more
    /// than `tol` anywhere over the loft, not one because they meet at a point.
    fn same(&self, other: &Self, extent: &[Point3], tol: f64) -> bool {
        let s = self.normal.dot(other.normal).signum();
        parallel(self.normal, other.normal)
            && extent
                .iter()
                .all(|x| (self.height(*x) - s * other.height(*x)).abs() <= tol)
    }
}

/// Whether the unit vectors `a` and `b` are parallel ([`ANGLE`]).
fn parallel(a: Vec3, b: Vec3) -> bool {
    a.cross(b).length() <= ANGLE
}

/// The plane through `pts` when they span one (not all within `tol` of one line) and all lie in
/// it within `tol`.
fn plane_through(pts: &[Point3], tol: f64) -> Option<SidePlane> {
    let a = *pts.first()?;
    let b = pts
        .iter()
        .copied()
        .max_by(|p, q| a.distance(*p).total_cmp(&a.distance(*q)))?;
    let ab = (b - a).unitize().ok()?;
    let off = |p: Point3| {
        let v = p - a;
        v - ab * v.dot(ab)
    };
    let c = pts
        .iter()
        .copied()
        .max_by(|p, q| off(*p).length().total_cmp(&off(*q).length()))?;
    if off(c).length() <= tol {
        return None;
    }
    let normal = ab.cross(off(c)).unitize().ok()?;
    let plane = SidePlane { origin: a, normal };
    plane.holds(pts, tol).then_some(plane)
}

/// The kept planes' one or two directions: the first plane and the first not parallel to it,
/// when every plane is parallel to one of the two. `None` for no planes or three directions.
pub(super) fn directions(planes: &[SidePlane]) -> Option<(SidePlane, Option<SidePlane>)> {
    let (p, rest) = planes.split_first()?;
    let q = rest.iter().find(|q| !parallel(p.normal, q.normal)).copied();
    let fits = rest
        .iter()
        .all(|r| parallel(p.normal, r.normal) || q.is_some_and(|q| parallel(q.normal, r.normal)));
    fits.then_some((*p, q))
}

/// The planes a railed loft's stations keep (module docs): `columns[k][s]` holds the control
/// points of section `s`'s k-th curve, `rails` each rail's control points, `size` the loft's
/// size. Empty when it keeps none (also for a value not finite, or not one or two rails).
#[must_use]
pub fn side_planes(
    columns: &[Vec<Vec<Point3>>],
    rails: &[Vec<Point3>],
    size: f64,
) -> Vec<SidePlane> {
    let finite = |p: &Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    let usable = size.is_finite()
        && size > 0.0
        && (1..=2).contains(&rails.len())
        && rails.iter().all(|r| !r.is_empty() && r.iter().all(finite));
    if !usable {
        return Vec::new();
    }
    let tol = FLAT * size;
    let extent: Vec<Point3> = columns
        .iter()
        .flatten()
        .flatten()
        .chain(rails.iter().flatten())
        .copied()
        .collect();
    if !extent.iter().all(finite) {
        return Vec::new();
    }
    let mut planes: Vec<SidePlane> = Vec::new();
    for column in columns {
        let pts: Vec<Point3> = column.iter().flatten().copied().collect();
        let Some(plane) = plane_through(&pts, tol) else {
            continue;
        };
        let kept = rails.iter().any(|r| plane.holds(r, tol));
        if kept && !planes.iter().any(|p| p.same(&plane, &extent, tol)) {
            planes.push(plane);
        }
    }
    if directions(&planes).is_some() {
        planes
    } else {
        Vec::new()
    }
}

/// The station move that keeps `planes` (module docs), or `None` where the geometry has the
/// station turned instead (decided from the sizes the rails ask and the planes, before the move
/// is built: module docs, "When the station turns instead"): `pairs` each guided point with its
/// rail's point, `middle` the station's middle, `dir` the loft's unit direction there, `size`
/// the loft's size. The caller has made the turn first, so the turn's refusals come before this.
pub(super) fn kept_map(
    pairs: &[(Point3, Point3)],
    planes: &[SidePlane],
    middle: Point3,
    dir: Vec3,
    fit: RailFit,
    size: f64,
) -> Option<Affine> {
    let (p, q) = directions(planes)?;
    // the longest a move carries: the station (within the loft's size) and the rails' chord
    let reach = match pairs {
        [(g1, r1), (g2, r2)] => size.max(g1.distance(*g2)).max(r1.distance(*r2)),
        _ => size,
    };
    // two directions of planes only where they cross well enough to land the guided points
    // ([`crosses_well`]); planes crossing at a hair are one direction, each checked below
    let q = q.filter(|q| crosses_well(p.normal, q.normal, reach, size));
    // the line the planes run along, and the two ways across it the station is sized: along
    // the plane and its normal (one direction), or along each plane (two)
    let unit = |v: Vec3| (v.length() > ANGLE).then(|| v.unitize().ok()).flatten();
    let (d, e1, e2) = match q {
        None => {
            let n = p.normal;
            let d = unit(dir - n * dir.dot(n))?;
            (d, n.cross(d), n)
        }
        Some(q) => {
            let d = unit(p.normal.cross(q.normal))?;
            (d, p.normal.cross(d), q.normal.cross(d))
        }
    };
    // `v`'s parts along e1 and e2 (`v - d (v . d) = s e1 + t e2`), by the dual ways f1, f2
    let (f1, f2) = (e2.cross(d), d.cross(e1));
    let (n1, n2) = (e1.dot(f1), e2.dot(f2));
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(n1.abs() > ANGLE && n2.abs() > ANGLE) {
        return None;
    }
    let parts = |v: Vec3| (v.dot(f1) / n1, v.dot(f2) / n2);
    let tol = FLAT * size;
    let tiny = 1e-6 * size.max(1e-9);
    let (from, to, k1, k2, lean) = match pairs {
        [(p, q)] => {
            // the turn's size, about the station's middle across the loft's direction
            let flat = |v: Vec3| v - dir * v.dot(dir);
            let (ap, rp) = (flat(*p - middle), flat(*q - middle));
            let (la, lr) = (ap.length(), rp.length());
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !(la > tiny && lr > tiny) {
                return None;
            }
            let k = lr / la;
            let (k1, k2) = match fit {
                RailFit::Scale => (k, k),
                RailFit::Stretch => {
                    let u = ap * (1.0 / la);
                    (
                        1.0 + (k - 1.0) * u.dot(f1) * u.dot(e1) / n1,
                        1.0 + (k - 1.0) * u.dot(f2) * u.dot(e2) / n2,
                    )
                }
            };
            (*p, *q, k1, k2, Vec3::ZERO)
        }
        [(p1, q1), (p2, q2)] => {
            // carried with the guided point whose rail point is nearest a kept plane
            let off = |x: Point3| {
                planes
                    .iter()
                    .map(|pl| pl.height(x).abs())
                    .fold(f64::INFINITY, f64::min)
            };
            let (from, to, a, r) = if off(*q2) < off(*q1) {
                (*p2, *q2, *p1 - *p2, *q1 - *q2)
            } else {
                (*p1, *q1, *p2 - *p1, *q2 - *q1)
            };
            let flat = a - d * a.dot(d);
            let len = flat.length();
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !(len > tiny) {
                return None;
            }
            let ((a1, a2), (r1, r2)) = (parts(a), parts(r));
            // a way's size: none asked (both chords in that way's plane), the rails' over the
            // plain chord's where it runs that way, else no kept move
            let way = |ai: f64, ri: f64| -> Option<Option<f64>> {
                if ai.abs() <= 2.0 * tol && ri.abs() <= 2.0 * tol {
                    Some(None)
                } else if ai.abs() >= SPAN * len {
                    Some(Some(ri / ai))
                } else {
                    None
                }
            };
            let (k1, k2) = match (way(a1, r1)?, way(a2, r2)?) {
                (Some(k1), Some(k2)) => (k1, k2),
                (Some(k), None) => (k, other(k, fit)),
                (None, Some(k)) => (other(k, fit), k),
                (None, None) => return None,
            };
            let lead = (r - a).dot(d);
            (from, to, k1, k2, flat * (lead / (len * len)))
        }
        _ => return None,
    };
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(k1 > 0.0 && k2 > 0.0 && k1.is_finite() && k2.is_finite()) {
        return None;
    }
    // Decided from the geometry, before a move is built ([`keeps_plane`]): the sizes keep every
    // plane or the station turns. The guided points land by construction (`from` goes to `to`,
    // the other point's chord to its rail's chord; a way neither chord runs is within `2 tol`
    // either side) and within `slack` of it in rounding ([`crosses_well`]), so only the planes
    // decide.
    let sizing = Sizing {
        d,
        f1: f1 * (1.0 / n1),
        f2: f2 * (1.0 / n2),
        e1,
        e2,
        k1,
        k2,
        lean,
    };
    // a point within `tol` of a plane (the guided point, its rail's point) moves within
    // (1 + k) tol of it: anything past that is a point that was not in the plane
    let slack = 2.0 * tol * (1.0 + k1.max(k2));
    let first = p.normal;
    if !planes
        .iter()
        .all(|pl| keeps_plane(pl, first, &sizing, from, to, size, slack))
    {
        return None;
    }
    let map = |v: Vec3| {
        d * (v.dot(d) + v.dot(lean)) + e1 * (k1 * v.dot(f1) / n1) + e2 * (k2 * v.dot(f2) / n2)
    };
    let m: Map = [map(Vec3::X), map(Vec3::Y), map(Vec3::Z)];
    Some(Affine { from, to, m })
}

/// The sizes a kept move gives a station, in its ways: `d` the line the planes run along (kept
/// as it is, leaning by `lean`), `e1` and `e2` the ways across it sized `k1` and `k2`, `f1` and
/// `f2` their dual ways (`v`'s part along `e1` is `v . f1`).
struct Sizing {
    d: Vec3,
    e1: Vec3,
    e2: Vec3,
    f1: Vec3,
    f2: Vec3,
    k1: f64,
    k2: f64,
    lean: Vec3,
}

/// Whether the sizes keep the plane `pl`, carried from `from` to `to` (`first` is the first kept
/// plane's normal), decided from the plane and the sizes before any move is built. The move
/// sizes a plane's heights by the size of the way across its direction (`k2` across the first
/// plane's direction, `k1` across the other), so it keeps the plane when two things hold, each
/// within `slack` over `size`:
/// - its tilt is sized alike: the part of its normal `m` along the loft (`m . d`, kept and
///   leaning) and across the other way (`m . e`, sized by the other size) is sized as its
///   height is. A plane square to `d` and to the other way (every plane exactly of the two
///   directions) has none; two kept planes almost parallel (within [`ANGLE`]) but tilted
///   from each other are kept only when the rails size both ways alike;
/// - its height above `to` is its height above `from` times its size (a plane through the
///   carried point and its rail's point is).
fn keeps_plane(
    pl: &SidePlane,
    first: Vec3,
    s: &Sizing,
    from: Point3,
    to: Point3,
    size: f64,
    slack: f64,
) -> bool {
    let m = pl.normal;
    let k = if parallel(m, first) { s.k2 } else { s.k1 };
    // the moved plane's height over a point `x` is `k` times the plane's height there plus
    // `tilt . (x - from)`: `tilt` is the part of the normal the move sizes otherwise than `k`
    let tilt = (s.d * (1.0 - k) + s.lean) * m.dot(s.d)
        + s.f1 * ((s.k1 - k) * m.dot(s.e1))
        + s.f2 * ((s.k2 - k) * m.dot(s.e2));
    // two ways in the plane: `d` taken into it, and square to that
    let along = s.d - m * s.d.dot(m);
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(along.length() > ANGLE) {
        return false;
    }
    let Ok(u) = along.unitize() else {
        return false;
    };
    let v = m.cross(u);
    // at the plane's point, and a size away from it two ways in it
    let at = pl.height(to) - k * pl.height(from) + tilt.dot(pl.origin - from);
    [at, at + tilt.dot(u) * size, at + tilt.dot(v) * size]
        .iter()
        .all(|h| h.abs() <= slack)
}

/// The rounding of a move sized along two crossing planes, per unit length it carries, times
/// the square of the sine between the planes (module docs, "Two planes crossing at a hair"):
/// the dot `n` of two computed unit vectors is off by at most about `2 EPSILON`, and the two
/// parts that cancel are each that share of a length over the sine.
const ROUNDING: f64 = 4.0 * f64::EPSILON;

/// Whether the planes with unit normals `a` and `b` cross well enough for the move to size the
/// station along each: the move's rounding over the longest length it carries, `ROUNDING reach
/// / s^2` for the sine `s` between them, is within the loft's tolerance (`FLAT size`). Then the
/// guided points land within `slack` of their rails (module docs).
fn crosses_well(a: Vec3, b: Vec3, reach: f64, size: f64) -> bool {
    let s = a.cross(b).length();
    // refuses NaN too
    ROUNDING * reach <= s * s * FLAT * size
}

/// The size of a way the plain chord does not span: the other way's with [`RailFit::Scale`],
/// kept with [`RailFit::Stretch`].
fn other(k: f64, fit: RailFit) -> f64 {
    match fit {
        RailFit::Scale => k,
        RailFit::Stretch => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{move_rail_station, station_map, turn_map};
    use super::{side_planes, SidePlane};
    use crate::math::{Point3, Vec3};
    use crate::sweep::stations::RailFit;

    const SIZE: f64 = 10.0;

    /// Kept planes and the station's guided points with their rails' points.
    type Case<'a> = (&'a [SidePlane], Vec<(Point3, Point3)>);

    fn p(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    fn plane(origin: Point3, normal: Vec3) -> SidePlane {
        SidePlane { origin, normal }
    }

    fn near(a: Point3, b: Point3) -> bool {
        a.distance(b) <= 1e-12
    }

    /// One kept plane x = 0, the loft along y, two rails: the first guided point stays on its
    /// rail at the origin, the second's chord (2, 0, 3) goes to (3, 0, 6), so the station is
    /// sized 2 along z (in the plane) and 1.5 along x (its normal): (1, 0, 1) goes to
    /// (1.5, 0, 2), the guided points land and the plane maps into itself.
    #[test]
    fn two_rails_and_one_plane_size_along_and_across_it() {
        let x0 = [plane(p(0.0, 0.0, 0.0), Vec3::X)];
        let pairs = [
            (p(0.0, 0.0, 0.0), p(0.0, 0.0, 0.0)),
            (p(2.0, 0.0, 3.0), p(3.0, 0.0, 6.0)),
        ];
        for fit in [RailFit::Scale, RailFit::Stretch] {
            let m = station_map(&pairs, &x0, p(1.0, 0.0, 1.0), Vec3::Y, fit, SIZE).unwrap();
            assert!(
                near(m.apply(p(1.0, 0.0, 1.0)), p(1.5, 0.0, 2.0)),
                "{:?}",
                m.apply(p(1.0, 0.0, 1.0))
            );
            for (g, r) in pairs {
                assert!(near(m.apply(g), r), "{g:?} went to {:?}", m.apply(g));
            }
            for x in [p(0.0, 4.0, -7.0), p(0.0, -3.0, 5.0)] {
                assert_eq!(m.apply(x).x, 0.0, "{x:?} left x = 0");
            }
        }
    }

    /// Two kept planes x = 0 and z = 0, the loft along y: the guided point (0, 0, 3) of the rail
    /// in x = 0 goes to (0, 0, 6), the one at (2, 0, 0) in z = 0 to (3, 0, 0), so z is sized 2
    /// and x 1.5 about the first: (1, 0, 1) goes to (1.5, 0, 2), and both planes map into
    /// themselves.
    #[test]
    fn two_rails_and_two_planes_size_along_each() {
        let planes = [
            plane(p(0.0, 0.0, 0.0), Vec3::X),
            plane(p(0.0, 0.0, 0.0), Vec3::Z),
        ];
        let pairs = [
            (p(0.0, 0.0, 3.0), p(0.0, 0.0, 6.0)),
            (p(2.0, 0.0, 0.0), p(3.0, 0.0, 0.0)),
        ];
        let m = station_map(
            &pairs,
            &planes,
            p(1.0, 0.0, 1.0),
            Vec3::Y,
            RailFit::Scale,
            SIZE,
        )
        .unwrap();
        assert!(
            near(m.apply(p(1.0, 0.0, 1.0)), p(1.5, 0.0, 2.0)),
            "{:?}",
            m.apply(p(1.0, 0.0, 1.0))
        );
        assert!(
            near(m.apply(p(0.0, 5.0, 7.0)), p(0.0, 5.0, 14.0)),
            "{:?}",
            m.apply(p(0.0, 5.0, 7.0))
        );
        assert!(
            near(m.apply(p(4.0, 1.0, 0.0)), p(6.0, 1.0, 0.0)),
            "{:?}",
            m.apply(p(4.0, 1.0, 0.0))
        );
        for (g, r) in pairs {
            assert!(near(m.apply(g), r), "{g:?} went to {:?}", m.apply(g));
        }
    }

    /// One rail in the kept plane x = 0, the station's middle at (6, 0, 0): the guided point
    /// (0, 0, 8) is 10 from it across the loft and the rail's point (0, 1, 4.5) 7.5, so the
    /// turn's size is 0.75. Scaled 0.75 both ways about the guided point and carried onto the
    /// rail, (2, 0, 0) goes to (1.5, 1, -1.5) and (0, 3, 5) to (0, 4, 2.25), still on x = 0;
    /// stretched, the sizes are 1 - 0.25 * 0.8^2 = 0.84 along z and 1 - 0.25 * 0.6^2 = 0.91
    /// along x, so (2, 0, 0) goes to (1.82, 1, -2.22). The turn instead tilts x = 0.
    #[test]
    fn one_rail_in_a_plane_sizes_the_station_as_the_turn_without_turning_it() {
        let x0 = [plane(p(0.0, 0.0, 0.0), Vec3::X)];
        let pairs = [(p(0.0, 0.0, 8.0), p(0.0, 1.0, 4.5))];
        let middle = p(6.0, 0.0, 0.0);
        let m = station_map(&pairs, &x0, middle, Vec3::Y, RailFit::Scale, SIZE).unwrap();
        assert!(
            near(m.apply(p(2.0, 0.0, 0.0)), p(1.5, 1.0, -1.5)),
            "{:?}",
            m.apply(p(2.0, 0.0, 0.0))
        );
        assert!(
            near(m.apply(p(0.0, 3.0, 5.0)), p(0.0, 4.0, 2.25)),
            "{:?}",
            m.apply(p(0.0, 3.0, 5.0))
        );
        assert!(near(m.apply(pairs[0].0), pairs[0].1));
        let m = station_map(&pairs, &x0, middle, Vec3::Y, RailFit::Stretch, SIZE).unwrap();
        assert!(
            near(m.apply(p(2.0, 0.0, 0.0)), p(1.82, 1.0, -2.22)),
            "{:?}",
            m.apply(p(2.0, 0.0, 0.0))
        );
        assert!(near(m.apply(pairs[0].0), pairs[0].1));
        let turn = turn_map(&pairs, middle, Vec3::Y, RailFit::Scale, SIZE).unwrap();
        assert!(
            turn.apply(p(0.0, 3.0, 5.0)).x.abs() > 0.1,
            "{:?}",
            turn.apply(p(0.0, 3.0, 5.0))
        );
    }

    /// One rail in x = 0 a hair above and below the foot of the station's middle (the middle
    /// at (0.42, 0, 0), the guided point at z = 0.001): the size stays the turn's, within 1e-5
    /// of one, instead of 1.5 or a refusal.
    #[test]
    fn one_rail_near_the_middle_line_keeps_the_turns_size() {
        let x0 = [plane(p(0.0, 0.0, 0.0), Vec3::X)];
        let middle = p(0.42, 0.0, 0.0);
        for z in [0.0015, -0.002] {
            let pairs = [(p(0.0, 0.0, 0.001), p(0.0, 0.0, z))];
            let m = station_map(&pairs, &x0, middle, Vec3::Y, RailFit::Scale, SIZE).unwrap();
            let size = m
                .apply(p(1.0, 0.0, 0.0))
                .distance(m.apply(p(0.0, 0.0, 0.0)));
            assert!((size - 1.0).abs() <= 1e-5, "z {z}: size {size}");
            assert!(near(m.apply(pairs[0].0), pairs[0].1));
            assert_eq!(m.apply(p(0.0, 2.0, 3.0)).x, 0.0);
        }
    }

    /// Where the kept move cannot follow the rails the station turns as before, with no
    /// refusal and no miss: a rail crossing the kept plane (a size through zero), rails nearly
    /// level along the plane moving apart along it (a way the chord does not run, just under
    /// and just over the tiny chord), a guided point off the plane its rail lies in.
    #[test]
    fn stations_the_kept_move_cannot_make_turn_as_before() {
        let x0 = [plane(p(0.0, 0.0, 0.0), Vec3::X)];
        let z0 = [plane(p(0.0, 0.0, 0.0), Vec3::Z)];
        let o = p(0.0, 0.0, 0.0);
        let cases: [Case<'_>; 5] = [
            (&x0, vec![(o, o), (p(2.0, 0.0, 3.0), p(-1.0, 0.0, 3.0))]),
            (
                &z0,
                vec![
                    (p(1.0, 0.0, 0.0), p(1.0, 0.0, 0.0)),
                    (p(1.0, 0.0, 5.0), p(3.0, 0.0, 5.0)),
                ],
            ),
            (
                &z0,
                vec![
                    (p(1.0, 0.0, 0.0), p(1.0, 0.0, 0.0)),
                    (p(1.0 + 1.1e-6 * SIZE, 0.0, 5.0), p(3.0, 0.0, 5.0)),
                ],
            ),
            (
                &z0,
                vec![
                    (p(1.0, 0.0, 0.0), p(1.0, 0.0, 0.0)),
                    (p(1.0 + 0.9e-6 * SIZE, 0.0, 5.0), p(3.0, 0.0, 5.0)),
                ],
            ),
            (&x0, vec![(p(0.5, 0.0, 3.0), p(0.0, 0.0, 4.0))]),
        ];
        for (planes, pairs) in cases {
            let middle = p(2.0, 0.0, 1.0);
            let m = station_map(&pairs, planes, middle, Vec3::Y, RailFit::Scale, SIZE).unwrap();
            let turn = turn_map(&pairs, middle, Vec3::Y, RailFit::Scale, SIZE).unwrap();
            for x in [p(1.0, 2.0, 3.0), p(-4.0, 0.5, 2.0)] {
                assert!(near(m.apply(x), turn.apply(x)), "{pairs:?}: not the turn");
            }
            for (g, r) in &pairs {
                assert!(
                    m.apply(*g).distance(*r) <= 1e-12,
                    "{pairs:?}: {g:?} went to {:?}",
                    m.apply(*g)
                );
            }
        }
    }

    /// Without planes the move is the turn, and its refusals stay the turn's.
    #[test]
    fn the_turns_refusals_come_first() {
        let x0 = [plane(p(0.0, 0.0, 0.0), Vec3::X)];
        let pairs = [
            (p(0.0, 0.0, 1.0), p(0.0, 3.0, 1.0)),
            (p(0.0, 1.0, 1.0), p(0.0, 4.0, 1.0)),
        ];
        let Err(err) = station_map(&pairs, &x0, p(1.0, 0.0, 0.0), Vec3::Y, RailFit::Scale, SIZE)
        else {
            unreachable!("rails coming together were not refused");
        };
        assert!(format!("{err:?}").contains("come together"), "{err:?}");
    }

    fn square_column(x: f64) -> Vec<Vec<Point3>> {
        vec![
            vec![p(x, 0.0, 0.0), p(x, 0.0, 4.0)],
            vec![p(x, 10.0, 0.0), p(x, 10.0, 4.0)],
        ]
    }

    /// Which planes a loft keeps: a column in x = 0 with a rail in it; not with the rail
    /// 2e-9 of the size off it; nothing for a value not finite; a flat side split in two
    /// columns with 1e-10 of noise is one plane; two parallel sides each with a rail are both
    /// kept; three directions keep none; two planes 2e-7 rad apart through one line are two.
    #[test]
    fn the_planes_a_loft_keeps() {
        let rail_in = |x: f64| vec![p(x, 0.0, 4.0), p(x, 10.0, 4.0)];
        let kept = side_planes(&[square_column(0.0)], &[rail_in(0.0)], SIZE);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].normal.cross(Vec3::X).length() <= 1e-15, "{kept:?}");
        assert!(side_planes(&[square_column(0.0)], &[rail_in(2e-9 * SIZE)], SIZE).is_empty());
        assert!(
            side_planes(&[square_column(0.0)], &[vec![p(f64::NAN, 0.0, 0.0)]], SIZE).is_empty()
        );
        let noisy = vec![
            vec![p(0.0, 0.0, 0.0), p(1e-10 * SIZE, 0.0, 2.0)],
            vec![p(0.0, 10.0, 0.0), p(0.0, 10.0, 2.0)],
        ];
        let upper = vec![
            vec![p(0.0, 0.0, 2.0), p(-1e-10 * SIZE, 0.0, 4.0)],
            vec![p(0.0, 10.0, 2.0), p(0.0, 10.0, 4.0)],
        ];
        assert_eq!(side_planes(&[noisy, upper], &[rail_in(0.0)], SIZE).len(), 1);
        let both = side_planes(
            &[square_column(0.0), square_column(3.0)],
            &[rail_in(0.0), rail_in(3.0)],
            SIZE,
        );
        assert_eq!(both.len(), 2, "{both:?}");
        let bottom = vec![
            vec![p(0.0, 0.0, 0.0), p(3.0, 0.0, 0.0)],
            vec![p(0.0, 10.0, 0.0), p(3.0, 10.0, 0.0)],
        ];
        let slope = vec![
            vec![p(3.0, 0.0, 0.0), p(0.0, 0.0, 4.0)],
            vec![p(3.0, 10.0, 0.0), p(0.0, 10.0, 4.0)],
        ];
        let corner = vec![p(0.0, 0.0, 0.0), p(0.0, 10.0, 0.0)];
        let slope_rail = vec![p(3.0, 0.0, 0.0), p(0.0, 0.0, 4.0), p(0.0, 10.0, 4.0)];
        assert!(side_planes(
            &[square_column(0.0), bottom, slope],
            &[corner, slope_rail],
            SIZE
        )
        .is_empty());
        let nearly = vec![
            vec![p(0.0, 0.0, 0.0), p(0.0, 0.0, 4.0)],
            vec![p(2e-6, 10.0, 0.0), p(2e-6, 10.0, 4.0)],
        ];
        let nearly_rail = vec![p(0.0, 0.0, 4.0), p(2e-6, 10.0, 4.0)];
        let two = side_planes(
            &[square_column(0.0), nearly],
            &[rail_in(0.0), nearly_rail],
            SIZE,
        );
        assert_eq!(
            two.len(),
            2,
            "two planes 2e-7 rad apart through one line part by 2e-6 over the loft: {two:?}"
        );
    }

    /// The planes x = 0 and x = 2e-7 y meet on the loft's z axis but part by 2e-6 at y = -10,
    /// 200 times the tolerance: both are kept, not one for their angle and a shared point. A
    /// rail on the z axis (in both) and one in x = 0 going from y = 10 to y = 20, so the
    /// station at z = 5 has its guided point (0, 10, 5) go to (0, 15, 5). Stretched, the rails
    /// size y by 1.5 and keep x, and the second plane's normal leans 2e-7 along y: its tilt is
    /// sized 1.5 against its heights' 1, 1e-7 over each unit, 1e-6 over the loft (the second
    /// side's point (-2e-6, -10, 5) would go to (-2e-6, -15, 5), 1e-6 off its plane). With
    /// both planes found that decides the turn before any move is built: this is the two-plane
    /// case where the sections turn. Scaled, x is sized 1.5 too and both planes are kept.
    #[test]
    fn two_planes_through_one_line_a_hair_apart_are_both_kept_and_moved() {
        let col = |x: f64, y: f64| {
            vec![
                vec![p(0.0, 0.0, 0.0), p(x, y, 0.0)],
                vec![p(0.0, 0.0, 10.0), p(x, y, 10.0)],
            ]
        };
        let rails = [
            vec![p(0.0, 0.0, 0.0), p(0.0, 0.0, 10.0)],
            vec![p(0.0, 10.0, 0.0), p(0.0, 20.0, 10.0)],
        ];
        let planes = side_planes(&[col(0.0, 10.0), col(-2e-6, -10.0)], &rails, SIZE);
        assert_eq!(planes.len(), 2, "{planes:?}");
        let off = |m: &super::Affine, x: Point3| {
            let y = m.apply(x);
            (y.x - 2e-7 * y.y).abs()
        };
        let side = p(-2e-6, -10.0, 5.0);
        let pairs = [
            (p(0.0, 0.0, 5.0), p(0.0, 0.0, 5.0)),
            (p(0.0, 10.0, 5.0), p(0.0, 15.0, 5.0)),
        ];
        let middle = p(0.0, 0.0, 5.0);
        let first_only = super::kept_map(
            &pairs,
            &planes[..1],
            middle,
            Vec3::Z,
            RailFit::Stretch,
            SIZE,
        )
        .unwrap();
        assert!(
            off(&first_only, side) > 9e-7,
            "{:?}",
            first_only.apply(side)
        );
        assert!(
            super::kept_map(&pairs, &planes, middle, Vec3::Z, RailFit::Stretch, SIZE).is_none(),
            "sizes tilting the second side 1e-6 off its plane over the loft kept it"
        );
        let m = station_map(&pairs, &planes, middle, Vec3::Z, RailFit::Stretch, SIZE).unwrap();
        let turn = turn_map(&pairs, middle, Vec3::Z, RailFit::Stretch, SIZE).unwrap();
        for x in [side, p(1.0, 2.0, 3.0)] {
            assert!(near(m.apply(x), turn.apply(x)), "{x:?}: not the turn");
        }
        let m = station_map(&pairs, &planes, middle, Vec3::Z, RailFit::Scale, SIZE).unwrap();
        assert!(off(&m, side) <= 1e-12, "{:?}", m.apply(side));
        assert!(m.apply(p(0.0, 3.0, 7.0)).x.abs() <= 1e-12);
        for (g, r) in pairs {
            assert!(near(m.apply(g), r), "{g:?} went to {:?}", m.apply(g));
        }
    }

    /// Two planes 1e-7 rad apart that do not meet are one direction of planes: a station that
    /// would not keep the second (its heights above the first sized by 1.5) turns as before,
    /// one that keeps both (sized 1 across them, 2 along) keeps them.
    #[test]
    fn nearly_parallel_planes_are_kept_only_where_the_move_keeps_both() {
        let planes = [
            plane(p(0.0, 0.0, 0.0), Vec3::X),
            plane(
                p(3.0, 0.0, 0.0),
                Vec3::new(1.0, -1e-7, 0.0).unitize().unwrap(),
            ),
        ];
        for (to, kept) in [(p(4.5, 0.0, 3.0), false), (p(3.0, 0.0, 6.0), true)] {
            let pairs = [(p(0.0, 0.0, 0.0), p(0.0, 0.0, 0.0)), (p(3.0, 0.0, 3.0), to)];
            let middle = p(1.0, 0.0, 1.0);
            let m = station_map(&pairs, &planes, middle, Vec3::Y, RailFit::Scale, SIZE).unwrap();
            let turn = turn_map(&pairs, middle, Vec3::Y, RailFit::Scale, SIZE).unwrap();
            let same = near(m.apply(p(0.0, 2.0, 5.0)), turn.apply(p(0.0, 2.0, 5.0)));
            assert_eq!(same, !kept, "{to:?}");
            if kept {
                assert!(
                    near(m.apply(p(0.0, 2.0, 5.0)), p(0.0, 2.0, 10.0)),
                    "{:?}",
                    m.apply(p(0.0, 2.0, 5.0))
                );
            }
        }
    }

    /// Two planes through the origin whose normals (1, 2, 3) and (1 + delta, 2, 3) cross at a
    /// sine of about 2.6e-6 (delta 1e-5, the review's case) up to about 2.6e-2 (delta 1e-1), the
    /// loft along the line they meet in, rails taking the guided point (1, 2, 0) to (1.5, 3, 0)
    /// (scaled) or to (1.5, 2.5, 0) (unequal sizes) from the origin, which stays: whatever move
    /// a station gets, its guided points land on their rails within the loft's tolerance
    /// (1e-9 of its size). Resolved along two planes crossing at 2.6e-6 the second guided point
    /// would land 2.5e-5 off (rounding over the sine squared); such planes are moved as one
    /// direction instead, and each kept plane still maps into itself.
    #[test]
    fn planes_crossing_at_a_hair_still_land_the_guided_points() {
        let o = p(0.0, 0.0, 0.0);
        let n1 = Vec3::new(1.0, 2.0, 3.0).unitize().unwrap();
        for delta in [1e-5, 1e-4, 1e-3, 1e-2, 1e-1] {
            let n2 = Vec3::new(1.0 + delta, 2.0, 3.0).unitize().unwrap();
            let planes = [plane(o, n1), plane(o, n2)];
            let dir = n1.cross(n2).unitize().unwrap();
            for to in [p(1.5, 3.0, 0.0), p(1.5, 2.5, 0.0)] {
                let pairs = [(o, o), (p(1.0, 2.0, 0.0), to)];
                for fit in [RailFit::Scale, RailFit::Stretch] {
                    let m = station_map(&pairs, &planes, p(1.0, 1.0, 1.0), dir, fit, SIZE).unwrap();
                    for (g, r) in pairs {
                        let miss = m.apply(g).distance(r);
                        assert!(miss <= 1e-9 * SIZE, "delta {delta} {to:?} {fit:?}: {miss}");
                    }
                    let Some(kept) = super::kept_map(&pairs, &planes, o, dir, fit, SIZE) else {
                        continue;
                    };
                    for pl in planes {
                        for x in [o + dir * 4.0, o + pl.normal.cross(dir) * 5.0] {
                            let off = pl.height(kept.apply(x)).abs();
                            assert!(off <= 1e-8 * SIZE, "delta {delta} {fit:?}: {off}");
                        }
                    }
                }
            }
        }
    }

    /// A half box with a flat top: its inner side on x = 0, its bottom on z = 0 and its top on
    /// z = 4, a rail along the top of the inner side (in x = 0 and z = 4) and one along the
    /// bottom's outer corner (in z = 0). The three planes run in two directions, so all three
    /// are kept: the outer corner (3, 0, 0) going to (4.5, 0, 0) sizes x by 1.5 and z by 1,
    /// so (1, 0, 1) goes to (1.5, 0, 1) and every plane maps into itself.
    #[test]
    fn a_half_box_with_a_flat_top_keeps_all_three_planes() {
        let flat = |a: [f64; 3], b: [f64; 3]| {
            vec![
                vec![p(a[0], 0.0, a[2]), p(b[0], 0.0, b[2])],
                vec![p(a[0], 10.0, a[2]), p(b[0], 10.0, b[2])],
            ]
        };
        let columns = [
            flat([0.0, 0.0, 0.0], [3.0, 0.0, 0.0]),
            flat([3.0, 0.0, 4.0], [0.0, 0.0, 4.0]),
            square_column(0.0),
        ];
        let rails = [
            vec![p(0.0, 0.0, 4.0), p(0.0, 10.0, 4.0)],
            vec![p(3.0, 0.0, 0.0), p(3.0, 10.0, 0.0)],
        ];
        let planes = side_planes(&columns, &rails, SIZE);
        assert_eq!(planes.len(), 3, "{planes:?}");
        let pairs = [
            (p(0.0, 0.0, 4.0), p(0.0, 0.0, 4.0)),
            (p(3.0, 0.0, 0.0), p(4.5, 0.0, 0.0)),
        ];
        let m = station_map(
            &pairs,
            &planes,
            p(1.0, 0.0, 2.0),
            Vec3::Y,
            RailFit::Scale,
            SIZE,
        )
        .unwrap();
        for (x, want) in [
            (p(1.0, 0.0, 1.0), p(1.5, 0.0, 1.0)),
            (p(2.0, 5.0, 4.0), p(3.0, 5.0, 4.0)),
            (p(2.0, 1.0, 0.0), p(3.0, 1.0, 0.0)),
            (p(0.0, 3.0, 2.0), p(0.0, 3.0, 2.0)),
        ] {
            assert!(near(m.apply(x), want), "{x:?} went to {:?}", m.apply(x));
        }
    }

    /// A caller's planes are checked: a normal of length 2 and planes in three directions are
    /// refused with their own words, not moved wrongly or misnamed.
    #[test]
    fn a_callers_planes_are_checked() {
        let pairs = [(p(0.0, 0.0, 8.0), p(0.0, 1.0, 4.5))];
        let middle = p(6.0, 0.0, 0.0);
        let o = p(0.0, 0.0, 0.0);
        let long = [plane(o, Vec3::X * 2.0)];
        let three = [plane(o, Vec3::X), plane(o, Vec3::Z), plane(o, Vec3::Y)];
        for (planes, words) in [
            (&long[..], "a plane a loft keeps has a unit normal"),
            (
                &three[..],
                "the planes a loft keeps run in one or two directions",
            ),
        ] {
            let got = move_rail_station(&[], &pairs, middle, Vec3::Y, RailFit::Scale, SIZE, planes);
            let Err(err) = got else {
                unreachable!("{planes:?} were taken");
            };
            assert!(format!("{err:?}").contains(words), "{err:?}");
        }
    }
}
