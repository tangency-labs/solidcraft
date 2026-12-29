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
//! **What a kept move guarantees.** Write `tol` for the loft's tolerance (`FLAT size`), `k` for
//! the larger of the move's two sizes and `slack` for `2 tol (1 + k)`: a point within `tol` of
//! a plane, sized by `k`, is within `k tol` of it, so no move can promise a plane less than
//! about that. Every station move [`kept_map`] returns
//! - **lands**: it carries each guided point within `slack + 4 tol` of its rail's point (the
//!   guided point the station is carried with, exactly);
//! - **keeps**: it carries every point of a kept plane that is within `size` of the plane's
//!   point to within `3 slack` of that plane.
//!
//! Both bounds grow with `k`: they hold the loft's tolerance over the station as sized, not as
//! it was. Sized 1000 times, a kept plane's points a size from its point may be carried about
//! `6000 tol` off it, which is `6 tol` of the 1000 sizes they are carried to; a guided point
//! `tol` off a kept plane its rail lies in lands about `1000 tol` off its rail's point.
//!
//! Both bound the point the move gives, `to + M (x - from)`. That point is then stored: each
//! coordinate of the sum is rounded to the nearest number a coordinate of its size holds, at
//! most half of `EPSILON` times the coordinate off, so the stored point `x'` is within
//! `EPSILON |x'| / 2` of the point the move gives (`|x'|` its distance from the origin). A
//! stored point is therefore within `slack + 4 tol + EPSILON |x'| / 2` of its rail's point and
//! within `3 slack + EPSILON |x'| / 2` of its kept plane. For a loft about the origin that
//! rounding is nothing (`1.1e-16` of the loft's size against a `tol` of `1e-9` of it). For a
//! loft more than about ten million times its size from the origin it passes `tol`: the
//! coordinates there do not hold a point that near a plane, whichever move made it. The
//! sections' own points are stored as coarsely and a turned station's are rounded alike, so no
//! station is turned for it and nothing is decided on it.
//!
//! Both are certified from the geometry before a move is built (`decide`): from the sizes the
//! rails ask, the planes, and bounds on the rounding of the move those sizes make. No move is
//! built and then tried. A station the certificate does not cover is turned instead (below),
//! so the kept planes are a gain where they hold and never a refusal.
//! - *Why it lands.* The move is `x -> to + M (x - from)` with `from` a guided point and `to`
//!   its rail's point, so that point lands exactly. With two rails the other guided point is
//!   `from` plus the plain chord `a`, and in exact arithmetic `M a` is the rails' chord `r`:
//!   along `d` by the lean, along a way the rails size by that size (`r_i / a_i` times `a_i`),
//!   and along a way neither chord runs within `slack` (the rails' chord has at most `2 tol`
//!   there and the plain chord at most `2 tol` before it is sized by at most `k`: the share of
//!   the tolerance a kept plane gets). The move's rounding (below) is within `tol` for each of
//!   its sources, at most three at once: the ways' frame, the sizes and the lean. (With two
//!   directions of planes and sizes up to 1, `sizes_well` asks what `crosses_well` asks: the
//!   frame's rounding and the sizes' are then one source, and the count is generous.)
//! - *Why it keeps.* A point `x` of a plane with normal `m` is carried to the height
//!   `at + w . (x - o)` above that plane: `o` is the plane's point, `at` the height `o` is
//!   carried to and `w = M^T m`, a closed form in the sizes. `keeps_plane` asks `|at| <= slack`
//!   and `size |w's part along the plane| <= slack`, so within `size` of `o` the height is
//!   within `2 slack`, and the move's rounding adds less than `slack` (the stored point's is
//!   counted apart, above). Planes exactly of the two directions never tilt. Two kept planes
//!   almost parallel (within [`ANGLE`], or crossing at a hair, below) but not one plane are
//!   tilted from each other, so rails that size the station differently across and along them
//!   (a stretch toward a rail along them) turn it.
//!
//! **When the station turns instead.** Each of these is decided from the geometry, before any
//! move is built:
//! - a size is not positive: a rail crosses a kept plane between sections, or a stretch toward
//!   a rail gives a way of two planes not square to each other a share that is not positive;
//! - a way the plain chord runs less than [`SPAN`] of its length is asked to change by the
//!   rails (no size it can trust);
//! - a kept plane's tilt or height is sized otherwise than the plane (`keeps_plane`, above);
//! - the chord between the two guided points has nothing across `d` to size: less than `1e-6`
//!   of the loft's size there (the turn's convention);
//! - the move's rounding would pass the tolerance (below): the loft runs square to its one
//!   direction of planes, one rail leads the other along `d` farther than a chord that short
//!   across `d` can lean, or a size is larger than a plane and its normal can carry (past
//!   about a million). Two planes crossing at an angle too small to carry the sizes along
//!   each are sized along the first and its normal instead (below), and turn only where that
//!   does not keep the second (`keeps_plane`).
//!
//! The turn is SolidCraft's construction. It keeps no plane, and it lands its guided points
//! within the rounding of its own products: it takes its size `k` and its lean over the
//! chord's own measure of its part across the loft's direction (`turn_map`), as the kept move
//! takes its lean (below), so in exact arithmetic the guided points land, and its products
//! with the chord round by at most `4 ROUNDING reach (1 + k + |lean|)` (`ROUNDING` and `reach`
//! below; the lean is the rails' lead over the chord's part across, none with one rail: the
//! move carries the chord once along the direction, `k` times across it and the third way,
//! and `|lean|` times in its lean, each product off by a few `EPSILON` of what it carries),
//! and by the stored point's rounding (above). A station turned because its lean is too long
//! for the kept move's tolerance leans as far turned, so it lands within that rounding, which
//! can pass `tol`. Whichever move its stations get, the loft bounds every guided edge against
//! its rail afterwards (`loft_rails`, the certificate).
//!
//! **The move's rounding.** The move divides by three numbers the geometry can make small and
//! multiplies by sizes it can make large. Each is bounded before the move is built, with
//! `ROUNDING` (`4 EPSILON`, the rounding of a dot or cross of computed unit vectors and what
//! it grows to) over `reach`, the longest length the move carries (the loft's size, the chord
//! between the guided points or the rails' chord):
//! - *Two planes crossing at a hair.* Sized along two crossing planes, the move parts a chord
//!   into the two ways across `d` by their dual ways, dividing by `n = e1 . (e2 x d)`, the sine
//!   `s` between the planes. `n` is off by about `2 EPSILON`, so the two parts (each up to the
//!   chord's length over `s`, cancelling back to the chord) carry about `4 EPSILON` times the
//!   chord over `s^2` of rounding (times the size: *A large size*, below): with normals
//!   (1, 2, 3) and (1.00001, 2, 3), `s` 2.6e-6, a chord of 2.2 landed 2.5e-5 off its rail. So
//!   two directions of planes are moved as two only when `ROUNDING reach <= s^2 FLAT size`
//!   (`crosses_well`: `s` at least about 9.4e-4 for a reach of the loft's size) and the sizes
//!   pass `sizes_well` (`s` at least about `9.4e-4 sqrt(k)`). Otherwise they are moved as one
//!   direction (along the first plane and its normal) and each is checked as a plane tilted
//!   from the first (`keeps_plane`), so a station that planes crossing closer keep is not
//!   turned for planes crossing a little wider.
//! - *The loft square to its planes.* With one direction of planes, `d` is the loft's direction
//!   taken into the plane, over its length `c` there (the sine between the direction and the
//!   plane's normal `n`). Rounding leaves `d` about `2 EPSILON / c` off the plane, and a normal
//!   off unit length by `v` (a caller's, within `1e-9`) another `v |dir . n| / c`; that share of
//!   a chord's height above the plane goes astray along `d`. So the station is sized along the
//!   plane only when `(ROUNDING + v |dir . n|) reach <= c FLAT size` (`runs_well`): `c` at
//!   least about 8.9e-7 for a reach of the loft's size and a unit normal.
//! - *A chord along the planes' line.* The station leans along `d` so that the second guided
//!   point follows its rail: `lean = flat lead / (a . flat)`, with `flat` the chord `a`'s part
//!   across `d` and `lead` how far the rails' chord runs ahead of it along `d`. The divisor is
//!   the chord's own measure of `flat`, the very number the move multiplies the lean by, so
//!   `M a` has the lead along `d` whatever rounding `flat` carries. (`|flat|^2` is the same
//!   number in exact arithmetic and not in rounding: `flat` is what is left of `a` when its
//!   part along `d` cancels, so it keeps about `3 EPSILON |a|` along `d`, `a . flat` and
//!   `|flat|^2` differ by `3 EPSILON |a|^2`, and divided by `|flat|^2` the guided point landed
//!   `|lead|` times that over `|flat|^2` off: 1.1e-4 for a chord of 3 running 1.1e-5 across
//!   with a lead of 5.) What is left is the rounding of the lean's own products: the lean is
//!   `|flat| |lead| / (a . flat)` long, so a dot with it over `reach` is off by about
//!   `ROUNDING |lead| reach |flat| / (a . flat)`, which is kept within the tolerance:
//!   `ROUNDING |lead| reach |flat| <= (a . flat) FLAT size` (`leans_well`). For a chord more
//!   than about `3e-7` rad from `d`, `a . flat` is `|flat|^2` within a percent and this is
//!   `ROUNDING |lead| reach <= |flat| FLAT size`. A chord with no lead leans by nothing, so
//!   however near `d` it runs it is sized like any other; one with a lead whose `a . flat`
//!   rounding has left not positive cannot lean, and the station turns.
//! - *A large size.* A size is a quotient too (`r_i / a_i`), applied to the part it was divided
//!   by. But the move finds that part again from the chord, as a dot over `n`, off by about
//!   `ROUNDING` times the chord over `n^2` (as above; `n` is 1 for a plane and its normal),
//!   and the size multiplies what it is off by. So the sizes are taken only when
//!   `ROUNDING max(1, k) reach <= n^2 FLAT size` (`sizes_well`): sizes up to about 1.1e6 along
//!   a plane and its normal for a reach of the loft's size, and along two planes crossing at
//!   1e-3 only sizes up to about 1.1; larger ones move such planes as one direction (above).
//!
//! What the turn refuses (a rail through the station's middle, rails coming together) is
//! refused first, by the turn, in its words.
//!
//! Upstream: none (SMLib has no loft along rails; SolidCraft's station map turned the station).

use super::Affine;
use crate::blend::fillet_section::interval::Ivl;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::sweep::stations::RailFit;

/// Points lie in a plane within this fraction of the loft's size (the convention of the loft's
/// collinearity check).
pub const FLAT: f64 = 1e-9;

/// Two directions are parallel when the sine of the angle between them is at most this: two
/// kept planes' normals (one direction of planes, else crossing).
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

/// The station move that keeps `planes`, or `None` where the geometry has the station turned
/// instead: `pairs` each guided point with its rail's point, `middle` the station's middle,
/// `dir` the loft's unit direction there, `size` the loft's size. Which of the two it is, is
/// decided first ([`decide`]); the move is then built from the sizes decided and is not tried.
/// A move returned lands the guided points and keeps the planes within the bounds of the module
/// docs ("What a kept move guarantees"). The caller has made the turn first, so the turn's
/// refusals come before this.
pub(super) fn kept_map(
    pairs: &[(Point3, Point3)],
    planes: &[SidePlane],
    middle: Point3,
    dir: Vec3,
    fit: RailFit,
    size: f64,
) -> Option<Affine> {
    decide(pairs, planes, middle, dir, fit, size).map(|kept| kept.map())
}

/// A station move that keeps the loft's planes, as decided ([`decide`]): `from` is carried to
/// `to` and the station is sized about it by `sizing`.
struct Kept {
    from: Point3,
    to: Point3,
    sizing: Sizing,
}

impl Kept {
    /// The move. Nothing is decided here.
    fn map(&self) -> Affine {
        let s = &self.sizing;
        let map = |v: Vec3| {
            s.d * (v.dot(s.d) + v.dot(s.lean))
                + s.e1 * (s.k1 * v.dot(s.f1) / s.n1)
                + s.e2 * (s.k2 * v.dot(s.f2) / s.n2)
        };
        Affine {
            from: self.from,
            to: self.to,
            m: [map(Vec3::X), map(Vec3::Y), map(Vec3::Z)],
        }
    }
}

/// Whether a station is moved keeping `planes`, and with which sizes: `Some` exactly when the
/// geometry certifies that the move those sizes make lands the guided points and keeps every
/// plane (module docs, "What a kept move guarantees"), `None` when the station is turned
/// (module docs, "When the station turns instead"). Everything is decided here, from the
/// geometry, before a move exists; arguments as [`kept_map`].
fn decide(
    pairs: &[(Point3, Point3)],
    planes: &[SidePlane],
    middle: Point3,
    dir: Vec3,
    fit: RailFit,
    size: f64,
) -> Option<Kept> {
    // a loft of no size has no tolerance to keep a plane within (as `side_planes` keeps none)
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(size > 0.0 && size.is_finite()) {
        return None;
    }
    let (p, q) = directions(planes)?;
    // the longest a move carries: the station (within the loft's size) and the rails' chord
    let reach = match pairs {
        [(g1, r1), (g2, r2)] => size.max(g1.distance(*g2)).max(r1.distance(*r2)),
        _ => size,
    };
    // Two directions of planes are sized along each plane where they cross well enough
    // ([`crosses_well`]) and the two ways can carry the sizes asked ([`sizes_well`]); else, as
    // for planes crossing at a hair, along the first plane and its normal, each plane checked
    // as tilted from the first ([`keeps_plane`]). Both are decided before any move is built and
    // certify the same guarantee, so a crossing angle just past [`crosses_well`] does not turn
    // a station that a smaller one keeps.
    let decide_with =
        |q: Option<SidePlane>| decide_in(pairs, planes, middle, dir, fit, size, reach, p, q);
    q.filter(|q| crosses_well(p.normal, q.normal, reach, size))
        .and_then(|q| decide_with(Some(q)))
        .or_else(|| decide_with(None))
}

/// [`decide`] in one frame: with `q` along each of the planes `p` and `q` (two directions),
/// without it along `p` and its normal; `reach` is the longest length the move carries, the
/// other arguments as [`kept_map`].
#[allow(clippy::too_many_arguments)] // the station, the planes and the frame, all decided here
fn decide_in(
    pairs: &[(Point3, Point3)],
    planes: &[SidePlane],
    middle: Point3,
    dir: Vec3,
    fit: RailFit,
    size: f64,
    reach: f64,
    p: SidePlane,
    q: Option<SidePlane>,
) -> Option<Kept> {
    let tol = FLAT * size;
    let tiny = 1e-6 * size.max(1e-9);
    // the line the planes run along, and the two ways across it the station is sized: along
    // the plane and its normal (one direction), or along each plane (two)
    let (d, e1, e2) = match q {
        None => {
            let n = p.normal;
            let along = dir - n * dir.dot(n);
            if !runs_well(n, dir, along.length(), reach, size) {
                return None;
            }
            let d = along.unitize().ok()?;
            (d, n.cross(d), n)
        }
        Some(q) => {
            let d = p.normal.cross(q.normal).unitize().ok()?;
            (d, p.normal.cross(d), q.normal.cross(d))
        }
    };
    // `v`'s parts along e1 and e2 (`v - d (v . d) = s e1 + t e2`), by the dual ways f1, f2
    let (f1, f2) = (e2.cross(d), d.cross(e1));
    let (n1, n2) = (e1.dot(f1), e2.dot(f2));
    // the two ways span the station across `d`: a normal of no length spans nothing
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(n1.abs() > ANGLE && n2.abs() > ANGLE) {
        return None;
    }
    let parts = |v: Vec3| (v.dot(f1) / n1, v.dot(f2) / n2);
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
            // the chord's part across `d`: some length to size (the turn's convention)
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
            // a way neither chord runs takes the other way's size (scale) or keeps its own
            // (stretch): both chords' hairs that way are within the tolerance of its plane, and
            // the guided point's lands within `slack` (module docs, "Why it lands")
            let (k1, k2) = match (way(a1, r1)?, way(a2, r2)?) {
                (Some(k1), Some(k2)) => (k1, k2),
                (Some(k), None) => (k, other(k, fit)),
                (None, Some(k)) => (other(k, fit), k),
                // neither way asked: a chord with a part across `d` runs one of them
                (None, None) => return None,
            };
            // the lean that puts the chord's lead along `d`, by the chord's own measure of its
            // part across (module docs, "A chord along the planes' line"); a chord with no lead
            // leans by nothing, whatever that measure
            let lead = (r - a).dot(d);
            let across = a.dot(flat);
            if !leans_well(lead, len, across, reach, size) {
                return None;
            }
            let lean = if lead.abs() > 0.0 {
                flat * (lead / across)
            } else {
                Vec3::ZERO
            };
            (from, to, k1, k2, lean)
        }
        _ => return None,
    };
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(k1 > 0.0 && k2 > 0.0 && k1.is_finite() && k2.is_finite()) {
        return None;
    }
    // sizes no larger than the two ways can carry within the tolerance
    if !sizes_well(k1.max(k2), n1.abs().min(n2.abs()), reach, size) {
        return None;
    }
    // The guided points land by construction (`from` goes to `to`, the other point's chord to
    // its rail's chord; along a way neither chord runs within `slack`) and the move's
    // rounding is bounded above ([`crosses_well`], [`runs_well`], [`leans_well`],
    // [`sizes_well`]), so what is left to decide is whether the sizes keep every plane
    // ([`keeps_plane`]).
    let sizing = Sizing {
        d,
        e1,
        e2,
        f1,
        f2,
        n1,
        n2,
        k1,
        k2,
        lean,
    };
    // a point within `tol` of a plane (the guided point, its rail's point) moves within
    // (1 + k) tol of it: anything past that is a point that was not in the plane
    let slack = 2.0 * tol * (1.0 + k1.max(k2));
    planes
        .iter()
        .all(|pl| keeps_plane(pl, &sizing, from, to, size, slack))
        .then_some(Kept { from, to, sizing })
}

/// The sizes a kept move gives a station, in its ways: `d` the line the planes run along (kept
/// as it is, leaning by `lean`), `e1` and `e2` the ways across it sized `k1` and `k2`, `f1` and
/// `f2` their dual ways with `n1 = e1 . f1` and `n2 = e2 . f2` (`v`'s part along `e1` is
/// `v . f1 / n1`). The move is
/// `M v = d (v . d + v . lean) + e1 k1 (v . f1) / n1 + e2 k2 (v . f2) / n2`.
struct Sizing {
    d: Vec3,
    e1: Vec3,
    e2: Vec3,
    f1: Vec3,
    f2: Vec3,
    n1: f64,
    n2: f64,
    k1: f64,
    k2: f64,
    lean: Vec3,
}

impl Sizing {
    /// `M^T m` for the move `M`: a point `x` carried to `to + M (x - from)` is then
    /// `m . (to - o) + (M^T m) . (x - from)` above the plane through `o` with normal `m`.
    fn back(&self, m: Vec3) -> Vec3 {
        (self.d + self.lean) * m.dot(self.d)
            + self.f1 * (self.k1 * m.dot(self.e1) / self.n1)
            + self.f2 * (self.k2 * m.dot(self.e2) / self.n2)
    }
}

/// Whether the sizes `s` keep the plane `pl` when the station is carried from `from` to `to`,
/// decided from the plane and the sizes before any move is built. A point `x` of the plane is
/// carried to the height `at + w . (x - o)` above it, with `o` the plane's point, `w = M^T m`
/// for its normal `m` ([`Sizing::back`]) and `at` the height `o` is carried to. So the sizes
/// keep the plane when
/// - `at` is nothing: the plane's height above `to` is the height the sizes give its height
///   above `from` (a plane through the carried point and its rail's point has neither);
/// - `w` has no part along the plane: the move sizes the plane's tilt as it sizes its
///   heights. Every plane exactly of the two directions is so; two kept planes almost
///   parallel but tilted from each other are only when the rails size both ways alike.
///
/// Each is asked within `slack`, the part along the plane over `size`: every point of the plane
/// within `size` of `o` is then carried within `2 slack` of the plane. That bounds the point
/// the move gives. The rounding of the point as stored (`EPSILON |x'| / 2`; module docs, "What
/// a kept move guarantees") comes on top and is not asked here: a turned station's points are
/// rounded alike, so turning the station for it would gain nothing.
fn keeps_plane(
    pl: &SidePlane,
    s: &Sizing,
    from: Point3,
    to: Point3,
    size: f64,
    slack: f64,
) -> bool {
    let m = pl.normal;
    let w = s.back(m);
    let at = pl.height(to) + w.dot(pl.origin - from);
    let along = w - m * (w.dot(m) / m.dot(m));
    // refuses NaN too
    at.abs() <= slack && along.length() * size <= slack
}

/// The rounding a dot or a cross of computed unit vectors carries, and what a move's quotients
/// make of it, per unit length the move carries (module docs, "The move's rounding"): such a
/// dot is off by at most about `2 EPSILON`, and each bound below counts it twice.
const ROUNDING: f64 = 4.0 * f64::EPSILON;

/// Whether the planes with unit normals `a` and `b` cross well enough for the move to size the
/// station along each: the move's rounding over the longest length it carries, `ROUNDING reach
/// / s^2` for the sine `s` between them, is within the loft's tolerance (`FLAT size`; module
/// docs, "Two planes crossing at a hair").
fn crosses_well(a: Vec3, b: Vec3, reach: f64, size: f64) -> bool {
    let s = a.cross(b).length();
    // refuses NaN too
    ROUNDING * reach <= s * s * FLAT * size
}

/// Whether a loft of unit direction `dir` runs along the planes of normal `n` well enough for
/// the move to size the station along and across them: `along` is the length of `dir` taken
/// into the plane, and what the line `d` made of it is off the plane (rounding, and a normal
/// off unit length), over the longest length the move carries, is within the loft's tolerance
/// (module docs, "The loft square to its planes").
fn runs_well(n: Vec3, dir: Vec3, along: f64, reach: f64, size: f64) -> bool {
    let skew = (n.dot(n) - 1.0).abs() * dir.dot(n).abs();
    // refuses NaN too
    (ROUNDING + skew) * reach <= along * FLAT * size
}

/// Whether a chord running `len` across the line `d` can lean by `lead` along it: the lean is
/// `len |lead| / across` long (`across` is the chord's own measure of `len^2`, `a . flat`), and
/// the rounding of its products over the longest length the move carries, `ROUNDING |lead|
/// reach len / across`, is within the loft's tolerance (module docs, "A chord along the planes'
/// line"). A chord with no lead leans by nothing; one with a lead whose measure rounding has
/// left not positive cannot lean.
fn leans_well(lead: f64, len: f64, across: f64, reach: f64, size: f64) -> bool {
    // refuses NaN too
    lead.abs() <= 0.0 || ROUNDING * lead.abs() * reach * len <= across * FLAT * size
}

/// Whether the two ways across `d` can carry sizes up to `k`: `n` is the smaller of the ways'
/// `e . f` (the sine between two crossing planes, 1 for a plane and its normal), and the
/// rounding of a chord's part along a way, sized, over the longest length the move carries,
/// `ROUNDING max(1, k) reach / n^2`, is within the loft's tolerance (module docs, "A large
/// size").
fn sizes_well(k: f64, n: f64, reach: f64, size: f64) -> bool {
    // refuses NaN too
    ROUNDING * k.max(1.0) * reach <= n * n * FLAT * size
}

/// The size of a way the plain chord does not span: the other way's with [`RailFit::Scale`],
/// kept with [`RailFit::Stretch`].
fn other(k: f64, fit: RailFit) -> f64 {
    match fit {
        RailFit::Scale => k,
        RailFit::Stretch => 1.0,
    }
}

/// Whether a quadratic guided chord loses a direction used by the kept map anywhere on a
/// whole height interval. The quartic `a_i² - SPAN² |a_flat|²` is negative exactly inside
/// the same directional cone that `decide_in` excludes at one station. Bernstein bounds in
/// rounded intervals decide it; no station placement participates in the decision.
///
/// Directions compatible with an identically zero component, and undecided bounds, leave
/// the old construction alone. This also keeps a chord lying wholly in one sizing plane.
pub(super) fn chord_loses_direction(
    k: &Kernel,
    chord: &[[Ivl; 3]; 3],
    planes: &[SidePlane],
    dir: Vec3,
) -> Result<bool> {
    let Some((p, q)) = directions(planes) else {
        return Ok(false);
    };
    let d = match q {
        Some(q) => p.normal.cross(q.normal).unitize(),
        None => (dir - p.normal * dir.dot(p.normal)).unitize(),
    };
    let Ok(d) = d else {
        return Ok(false);
    };
    let e1 = p.normal.cross(d);
    let e2 = q.map_or(p.normal, |q| q.normal.cross(d));
    let (f1, f2) = (e2.cross(d), d.cross(e1));
    let dot =
        |[x, y, z]: [Ivl; 3], v: Vec3| x * Ivl::from(v.x) + y * Ivl::from(v.y) + z * Ivl::from(v.z);
    let flat = chord.map(|[x, y, z]| {
        let along = dot([x, y, z], d);
        [
            x - along * Ivl::from(d.x),
            y - along * Ivl::from(d.y),
            z - along * Ivl::from(d.z),
        ]
    });
    for (f, n) in [(f1, e1.dot(f1)), (f2, e2.dot(f2))] {
        if n.abs() <= ANGLE {
            continue;
        }
        let part = chord.map(|a| dot(a, f) / Ivl::from(n));
        if part.iter().all(|a| a.lo <= 0.0 && a.hi >= 0.0) {
            continue;
        }
        let mut cone = vec![Ivl::from(0.0); 5];
        let binomial2 = [1.0, 2.0, 1.0];
        let binomial4 = [1.0, 4.0, 6.0, 4.0, 1.0];
        for (i, (ai, wi)) in part.iter().zip(binomial2).enumerate() {
            for (j, (aj, wj)) in part.iter().zip(binomial2).enumerate() {
                let (Some(a), Some(b), Some(w), Some(c)) = (
                    flat.get(i),
                    flat.get(j),
                    binomial4.get(i + j),
                    cone.get_mut(i + j),
                ) else {
                    continue;
                };
                let squared = a
                    .iter()
                    .zip(b)
                    .fold(Ivl::from(0.0), |v, (x, y)| v + *x * *y);
                let threshold = Ivl::from(SPAN) * Ivl::from(SPAN);
                let share = Ivl::from(wi) * Ivl::from(wj) / Ivl::from(*w);
                *c = *c + (*ai * *aj - threshold * squared) * share;
            }
        }
        if negative_somewhere(k, cone)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A bounded Bernstein sign proof. Exhaustion leaves the construction unchanged rather than
/// inventing a refusal. Each subdivision is cancellable; endpoint signs are certified values,
/// and a nonnegative control hull proves the whole piece nonnegative.
fn negative_somewhere(k: &Kernel, c: Vec<Ivl>) -> Result<bool> {
    let mut open = vec![c];
    for _ in 0..4096 {
        k.check_cancelled(super::OP)?;
        let Some(c) = open.pop() else {
            return Ok(false);
        };
        if c.iter().all(|v| v.lo >= 0.0) {
            continue;
        }
        if c.first().is_some_and(|v| v.hi < 0.0) || c.last().is_some_and(|v| v.hi < 0.0) {
            return Ok(true);
        }
        let (mut a, mut b, mut level) = (Vec::new(), Vec::new(), c);
        while let (Some(&first), Some(&last)) = (level.first(), level.last()) {
            a.push(first);
            b.push(last);
            level = level
                .iter()
                .zip(level.iter().skip(1))
                .map(|(x, y)| (*x + *y) * Ivl::from(0.5))
                .collect();
        }
        b.reverse();
        open.push(b);
        open.push(a);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::super::{move_rail_station, station_map, turn_map};
    use super::{side_planes, SidePlane, FLAT, ROUNDING};
    use crate::math::{Point3, Vec3};
    use crate::sweep::loft_sections::runs::SectionCurve;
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

    /// The rounding of a point stored at `x`, `EPSILON |x| / 2` (module docs, "What a kept move
    /// guarantees").
    fn stored(x: Point3) -> f64 {
        0.5 * f64::EPSILON * x.distance(p(0.0, 0.0, 0.0))
    }

    /// The rounding a turned station's guided points land within (module docs, "When the
    /// station turns instead"): `4 ROUNDING reach (1 + k + |lean|)`, with the turn's own size
    /// `k` and lean, both over the chord's measure of its part across the loft's direction.
    fn turn_rounding(pairs: &[(Point3, Point3)], middle: Point3, dir: Vec3, size: f64) -> f64 {
        let (a, r, two) = match pairs {
            [(g, q)] => (*g - middle, *q - middle, false),
            [(g1, q1), (g2, q2)] => (*g2 - *g1, *q2 - *q1, true),
            _ => unreachable!("one or two rails"),
        };
        let flat = |v: Vec3| v - dir * v.dot(dir);
        let across = a.dot(flat(a).unitize().unwrap());
        let k = flat(r).length() / across;
        let lean = if two {
            (r - a).dot(dir).abs() / across
        } else {
            0.0
        };
        let reach = size.max(a.length()).max(r.length());
        4.0 * ROUNDING * reach * (1.0 + k + lean)
    }

    /// What a kept move guarantees (module docs), asserted on one station. Where the decision
    /// keeps the planes, the move it makes lands each guided point within `slack + 4 tol` of
    /// its rail's point and carries each kept plane's points (the plane's point, and a size
    /// away from it eight ways) within `3 slack` of the plane. Where it does not, `station_map`
    /// gives the turn. Either way `station_map` refuses what the turn refuses, and the turn,
    /// where it is not refused, lands each guided point within the rounding of its size and
    /// lean (`turn_rounding`; module docs, "When the station turns instead"). Each bound takes
    /// the rounding of the point as stored (`stored`). (That `station_map` gives the kept move
    /// where the decision keeps is a check of its wiring only: it builds that move from the
    /// same decision.) Returns whether the planes were kept.
    fn guarantee_holds(
        pairs: &[(Point3, Point3)],
        planes: &[SidePlane],
        middle: Point3,
        dir: Vec3,
        fit: RailFit,
        size: f64,
    ) -> bool {
        let what = || format!("{pairs:?} {planes:?} dir {dir:?} {fit:?} size {size}");
        let turn = turn_map(pairs, middle, dir, fit, size);
        let got = station_map(pairs, planes, middle, dir, fit, size);
        assert_eq!(got.is_ok(), turn.is_ok(), "{}: the turn's refusal", what());
        if let Ok(turn) = &turn {
            let rounding = turn_rounding(pairs, middle, dir, size);
            for (g, r) in pairs {
                let miss = turn.apply(*g).distance(*r);
                assert!(
                    miss <= rounding + stored(*r),
                    "{}: turned, {g:?} lands {miss:e} off its rail, rounding {rounding:e}",
                    what()
                );
            }
        }
        let probes = [
            middle,
            middle + Vec3::new(0.3, -0.2, 0.5) * size,
            middle + Vec3::new(-0.4, 0.1, 0.2) * size,
        ];
        let same = |a: &super::Affine, b: &super::Affine| {
            probes
                .iter()
                .all(|x| a.apply(*x).distance(b.apply(*x)) == 0.0)
        };
        let Some(kept) = super::decide(pairs, planes, middle, dir, fit, size) else {
            if let (Ok(got), Ok(turn)) = (&got, &turn) {
                assert!(same(got, turn), "{}: turned, and not the turn", what());
            }
            return false;
        };
        let s = &kept.sizing;
        let k = s.k1.max(s.k2);
        assert!(
            s.k1 > 0.0 && s.k2 > 0.0 && k.is_finite(),
            "{}: sizes {} and {}",
            what(),
            s.k1,
            s.k2
        );
        let slack = 2.0 * FLAT * size * (1.0 + k);
        let m = kept.map();
        if let Ok(got) = &got {
            assert!(same(got, &m), "{}: kept, and not the kept move", what());
        }
        for (g, r) in pairs {
            let miss = m.apply(*g).distance(*r);
            assert!(
                miss <= slack + 4.0 * FLAT * size + stored(*r),
                "{}: {g:?} lands {miss:e} off its rail, slack {slack:e}",
                what()
            );
        }
        for pl in planes {
            // two ways in the plane, square to each other
            let n = pl.normal;
            let u = [Vec3::X, Vec3::Y, Vec3::Z]
                .into_iter()
                .map(|e| e - n * e.dot(n))
                .max_by(|a, b| a.length().total_cmp(&b.length()))
                .unwrap()
                .unitize()
                .unwrap();
            let v = n.cross(u);
            for (i, j) in [
                (0.0, 0.0),
                (1.0, 0.0),
                (-1.0, 0.0),
                (0.0, 1.0),
                (0.0, -1.0),
                (0.6, 0.8),
                (-0.8, 0.6),
                (0.6, -0.8),
                (-0.8, -0.6),
            ] {
                let x = pl.origin + u * (i * size) + v * (j * size);
                let moved = m.apply(x);
                let off = pl.height(moved).abs();
                assert!(
                    off <= 3.0 * slack + stored(moved),
                    "{}: {x:?} of {pl:?} is carried {off:e} off it, slack {slack:e}",
                    what()
                );
            }
        }
        true
    }

    /// The guarantee over a grid of degenerate stations (module docs, "What a kept move
    /// guarantees"), in a frame off the axes and for lofts of three sizes:
    /// - kept planes: one; two apart, parallel and 1e-7 from parallel; two through one line
    ///   1e-9 to 5e-7 apart (one direction), crossing at a hair (2e-6 to 9e-4, moved as one
    ///   direction), crossing well (1e-3 to 45 degrees) and square;
    /// - the loft along the planes' line, off it in the first plane and out of it (1e-6 and
    ///   0.3; out of it also by 1e-9, a review's direction), and square to the first plane:
    ///   exactly, and within 1e-9, 5e-7, 2e-6 and 1e-3;
    /// - two rails: the chord between the guided points across the line by 0.9e-6 of the size
    ///   (nothing to size) up to 0.4, along it by nothing, 0.3 of the size or 20 sizes (as
    ///   near the line as 5.5e-8), lying in the first plane, along its normal, between the
    ///   two, and a hair off the plane inside and outside the tolerance; the rails asking the
    ///   same size both ways, unlike sizes, a negative one (a rail crossing the plane), a
    ///   thousandth and a thousand, and nothing left of one way; leading by nothing, a little,
    ///   half the size back and a hundred sizes;
    /// - one rail: the guided point on the planes' line, in the first plane, off it inside
    ///   and outside the tolerance; sizes of 1, 0.75, 2 and a thousandth, leading or not;
    /// - `Scale` and `Stretch`.
    ///
    /// Every station the decision keeps lands its guided points and keeps its planes within the
    /// stated bounds; every other is turned; each kind of planes has stations of both sorts;
    /// and stations whose chord is nearly along the line are kept and land too. Every station's
    /// turn that is not refused lands its guided points within the rounding of its size and
    /// lean, the stations with rails almost in line along the loft among them (a chord 20 sizes
    /// along the loft and 1.1e-6 of one across it, led by up to 100 sizes). How many stations
    /// of each kind are kept and turned is pinned.
    #[test]
    fn a_kept_move_lands_and_keeps_over_degenerate_stations() {
        let unit = |v: Vec3| v.unitize().unwrap();
        // the line `l` the planes run along, `b` across it in the first plane, `n` its normal
        let n = unit(Vec3::new(1.0, 2.0, 3.0));
        let l = unit(Vec3::new(2.0, -1.0, 0.0));
        let b = n.cross(l);
        let mut kinds: Vec<(&str, usize, usize)> = Vec::new();
        let mut tally = |kind: &'static str, kept: bool| {
            if !kinds.iter().any(|(name, _, _)| *name == kind) {
                kinds.push((kind, 0, 0));
            }
            for (name, yes, no) in &mut kinds {
                if *name == kind {
                    *(if kept { yes } else { no }) += 1;
                }
            }
        };
        let mut near_the_line = 0_usize;
        for (pass, scale) in [1.0, 1e-3, 1e3].into_iter().enumerate() {
            let size = SIZE * scale;
            let o = p(3.0 * scale, -2.0 * scale, scale);
            let through = |t: f64| vec![plane(o, n), plane(o, unit(n + b * t))];
            let up = o + n * (0.3 * size);
            let mut sets: Vec<(&'static str, Vec<SidePlane>)> = vec![
                ("one plane", vec![plane(o, n)]),
                ("two planes apart", vec![plane(o, n), plane(up, n)]),
                (
                    "two planes apart, a hair from parallel",
                    vec![plane(o, n), plane(up, unit(n + l * 1e-7))],
                ),
                ("two planes square", vec![plane(o, n), plane(o, b)]),
            ];
            for t in [1e-9, 5e-7] {
                sets.push(("two planes a hair from one", through(t)));
            }
            for t in [2e-6, 1e-4, 9e-4] {
                sets.push(("two planes crossing at a hair", through(t)));
            }
            for t in [1e-3, 1e-2, 1.0] {
                sets.push(("two planes crossing well", through(t)));
            }
            let dirs = [
                l,
                unit(l + b * 1e-6),
                unit(l + b * 0.3),
                unit(l + n * 1e-6),
                unit(l + n * 0.3),
                unit(n + l * 5e-7),
                unit(n + l * 2e-6),
                unit(n + l * 1e-3),
                unit(n + l * 1e-9),
                n,
                unit(l + n * 1e-9),
            ];
            let middle = o + (b * 0.2 + n * 0.1) * size;
            for (kind, planes) in &sets {
                for (at, dir) in dirs.iter().enumerate() {
                    // the other sizes of loft take every third direction
                    if pass > 0 && at % 3 != 0 {
                        continue;
                    }
                    for axial in [0.0, 0.3, 20.0] {
                        for across in [0.9e-6, 1.1e-6, 1e-4, 1e-2, 0.4] {
                            for (wb, wn) in
                                [(1.0, 0.0), (0.0, 1.0), (0.6, 0.8), (1.0, 1e-9), (1.0, 1e-4)]
                            {
                                for (kb, kn) in [
                                    (1.0, 1.0),
                                    (1.5, 1.5),
                                    (2.0, 0.5),
                                    (1.0, -1.0),
                                    (1e-3, 1e3),
                                    (0.0, 1.0),
                                ] {
                                    for (lead, carried) in
                                        [(0.0, 0.0), (0.01, 0.05), (-0.5, 0.0), (100.0, 0.0)]
                                    {
                                        let way = b * wb + n * wn;
                                        let sized = b * (wb * kb) + n * (wn * kn);
                                        let a = (l * axial + way * across) * size;
                                        let r = (l * (axial + lead) + sized * across) * size;
                                        let to = o + l * (carried * size);
                                        let pairs = [(o, to), (o + a, to + r)];
                                        for fit in [RailFit::Scale, RailFit::Stretch] {
                                            let kept = guarantee_holds(
                                                &pairs, planes, middle, *dir, fit, size,
                                            );
                                            tally(kind, kept);
                                            if kept && axial > 0.0 && across <= 1e-4 {
                                                near_the_line += 1;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    for (gb, gn) in [(0.0, 0.0), (0.3, 0.0), (0.3, 1e-9), (0.3, 0.05)] {
                        for k in [1.0, 0.75, 2.0, 1e-3] {
                            for lead in [0.0, 0.2] {
                                let g = o + (l * 0.1 + b * gb + n * gn) * size;
                                let r = o + (l * (0.1 + lead) + b * (gb * k)) * size;
                                for fit in [RailFit::Scale, RailFit::Stretch] {
                                    let kept =
                                        guarantee_holds(&[(g, r)], planes, middle, *dir, fit, size);
                                    tally(kind, kept);
                                }
                            }
                        }
                    }
                }
            }
        }
        for (kind, kept, turned) in &kinds {
            assert!(
                *kept > 0 && *turned > 0,
                "{kind}: {kept} kept, {turned} turned"
            );
        }
        // the counts are pinned: a change to the decision that moves one says which
        let want: &[(&str, usize, usize)] = &[
            ("one plane", 20_454, 49_162),
            ("two planes apart", 10_965, 58_651),
            ("two planes apart, a hair from parallel", 3_909, 65_707),
            ("two planes square", 31_864, 37_752),
            ("two planes a hair from one", 33_143, 106_089),
            ("two planes crossing at a hair", 36_906, 171_942),
            ("two planes crossing well", 85_034, 123_814),
        ];
        assert_eq!(
            kinds.as_slice(),
            want,
            "kept and turned stations by kind of planes"
        );
        assert_eq!(
            near_the_line, 65_983,
            "kept stations whose chord is nearly along the line"
        );
    }

    /// A chord between the two guided points almost along the loft (from a review): two kept
    /// planes crossing at 1e-5 (moved as one direction), the loft along the line they meet in,
    /// the second guided point 3 along it and 1.1e-5 across from the first, its rail's point
    /// 5 farther along. The station leans 4.5e5 along the loft for each unit across. With the
    /// lean divided by the square of the chord's computed part across, the guided point landed
    /// 1.1e-4 off its rail; divided by the chord's own measure of that part it lands within the
    /// loft's tolerance (1e-9 of its size), the planes are kept, and it is still the kept move.
    /// The same holds over 400 such chords in planes and along lofts taken at random, 1.1e-5 to
    /// 1e-2 across, half of them also running along the plane's normal, with rails leading by
    /// up to 5 either way, scaled and stretched. A chord nearer the line still is sized as any
    /// other and lands; only a lead too long for the chord's part across turns it.
    #[test]
    fn a_chord_nearly_along_the_loft_still_lands_on_its_rail() {
        let o = p(0.0, 0.0, 0.0);
        let planes = [
            plane(
                o,
                Vec3::new(
                    -0.476_346_560_389_771_86,
                    -0.874_114_619_004_648_4,
                    0.094_960_977_497_031_74,
                ),
            ),
            plane(
                o,
                Vec3::new(
                    -0.476_339_993_199_186_6,
                    -0.874_118_874_119_430_8,
                    0.094_954_751_261_732_78,
                ),
            ),
        ];
        let dir = Vec3::new(
            0.584_651_315_557_373_9,
            -0.234_221_893_156_011_14,
            0.776_738_658_741_436_7,
        );
        let pairs = [
            (o, o),
            (
                p(
                    1.753_948_706_859_957_3,
                    -0.702_675_294_728_842_4,
                    2.330_217_020_795_062_8,
                ),
                p(
                    4.677_205_284_646_827,
                    -1.873_784_760_508_898,
                    6.213_910_314_502_246,
                ),
            ),
        ];
        for fit in [RailFit::Scale, RailFit::Stretch] {
            let m = station_map(&pairs, &planes, o, dir, fit, SIZE).unwrap();
            for (g, r) in pairs {
                let miss = m.apply(g).distance(r);
                assert!(miss <= 1e-9 * SIZE, "{fit:?}: {g:?} lands {miss:e} off");
            }
            assert!(
                guarantee_holds(&pairs, &planes, o, dir, fit, SIZE),
                "{fit:?}: turned"
            );
        }
        // a stream of numbers in -1 to 1, the same every run
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            #[allow(clippy::cast_precision_loss)] // 53 bits
            let x = (seed >> 11) as f64 / (1_u64 << 53) as f64;
            2.0 * x - 1.0
        };
        for across in [1.1e-5, 1e-4, 1e-3, 1e-2] {
            let mut worst = 0.0_f64;
            for i in 0..100 {
                let dir = Vec3::new(next(), next(), next()).unitize().unwrap();
                let w = Vec3::new(next(), next(), next());
                let w = (w - dir * w.dot(dir)).unitize().unwrap();
                let normal = dir.cross(w).unitize().unwrap();
                let planes = [plane(o, normal)];
                // every other chord also runs a quarter to three quarters as far along the
                // plane's normal as across in it, and its rail sizes that way by 0.95 to 1.05
                let up = if i % 2 == 0 {
                    0.0
                } else {
                    across * (0.5 + 0.25 * next())
                };
                let a = dir * (3.0 + next()) + w * across + normal * up;
                let r = a
                    + dir * (5.0 * next())
                    + w * (across * 0.05 * next())
                    + normal * (up * 0.05 * next());
                let pairs = [(o, o), (o + a, o + r)];
                for fit in [RailFit::Scale, RailFit::Stretch] {
                    assert!(
                        guarantee_holds(&pairs, &planes, o, dir, fit, SIZE),
                        "{pairs:?} {fit:?}: turned"
                    );
                    let m = station_map(&pairs, &planes, o, dir, fit, SIZE).unwrap();
                    worst = worst.max(m.apply(o + a).distance(o + r));
                }
            }
            assert!(worst <= 1e-9 * SIZE, "{across:e} across: {worst:e} off");
        }
        // a chord 200 along the line and 1.5e-4 across it (7.5e-7 rad from it): with no lead
        // the station leans by nothing and is sized 2 across, landing (0, 200, 3e-4) exactly;
        // a lead of 5 leans it within the tolerance (`5 * 8.9e-16 * 205 * 1.5e-4 = 1.4e-16`
        // against `2.25e-8 * 1e-8`); a lead of 20 would not (`5.9e-16`), so it turns
        let x0 = [plane(o, Vec3::X)];
        let g = p(0.0, 200.0, 1.5e-4);
        for (lead, kept) in [(0.0, true), (5.0, true), (20.0, false)] {
            let r = p(0.0, 200.0 + lead, 3e-4);
            let pairs = [(o, o), (g, r)];
            let got = guarantee_holds(&pairs, &x0, o, Vec3::Y, RailFit::Scale, SIZE);
            assert_eq!(got, kept, "lead {lead}");
            let m = station_map(&pairs, &x0, o, Vec3::Y, RailFit::Scale, SIZE).unwrap();
            if lead == 0.0 {
                assert_eq!(m.apply(g).distance(r), 0.0, "{:?}", m.apply(g));
            }
            if kept {
                let miss = m.apply(g).distance(r);
                assert!(miss <= 1e-9 * SIZE, "lead {lead}: {miss:e} off");
            }
        }
    }

    /// Rails almost in line along the loft, one leading the other (from a review): the kept
    /// plane x = 0, a loft's size of 250 (a tolerance of 2.5e-7), the loft's direction
    /// (1e-9, 1, 0), the first guided point staying at the origin and the second,
    /// (0, 200, 3e-4), going to (0, 500, 6e-4). The chord runs 3e-4 across the loft and its
    /// rail leads it by 300, a lean of a million: more than the kept move carries within the
    /// tolerance (`leans_well`: `8.9e-16 * 300 * 500 * 3e-4 = 4e-14` against
    /// `9e-8 * 2.5e-7 = 2.25e-14`), so the station is turned. The direction is a unit vector
    /// only to the last bit (its length is 1 + 5e-19), which leaves the chord's part across
    /// it, (-2e-7, 0, 3e-4), 2e-16 along it, and the chord's own measure of that part (its dot
    /// with the part's unit way) 4.4e-7 of it short of the part's length. With the turn's size
    /// and lean divided by that length the second guided point landed `300 * 4.4e-7 = 1.33e-4`
    /// off its rail's point, 500 times the tolerance; divided by the chord's own measure it
    /// lands within the tolerance, here and stretched.
    #[test]
    fn rails_almost_in_line_land_their_second_guided_point_when_the_station_turns() {
        let o = p(0.0, 0.0, 0.0);
        let x0 = [plane(o, Vec3::X)];
        let dir = Vec3::new(1e-9, 1.0, 0.0);
        let (g, r) = (p(0.0, 200.0, 3e-4), p(0.0, 500.0, 6e-4));
        let pairs = [(o, o), (g, r)];
        let size = 250.0;
        for fit in [RailFit::Scale, RailFit::Stretch] {
            assert!(
                !guarantee_holds(&pairs, &x0, o, dir, fit, size),
                "{fit:?}: kept"
            );
            let m = station_map(&pairs, &x0, o, dir, fit, size).unwrap();
            let miss = m.apply(g).distance(r);
            assert!(
                miss <= FLAT * size,
                "{fit:?}: {:?} is {miss:e} off",
                m.apply(g)
            );
            assert_eq!(m.apply(o).distance(o), 0.0, "{fit:?}: {:?}", m.apply(o));
        }
    }

    /// A kept move's bounds are on the move, and the point it gives is then stored in
    /// coordinates (module docs, "What a kept move guarantees"). The plane x = 3 y through
    /// (3 * 2^20, 2^20, 0), the loft along z and of size 2^-10 (a tolerance of 9.8e-13), the
    /// station scaled 1.5 about that point, so `slack` is 4.9e-12. The plane's point 2^-31
    /// times (3, 1, 0) from it, one step of the x coordinate there, goes 1.5 times as far: 4.5
    /// steps in x, which no coordinate holds, and 3 steps of y, which one does. So the stored
    /// point is half a step of x (2.3e-10) from the point the move gives and
    /// `2.3e-10 / sqrt(10) = 7.4e-11` off the plane: past `3 slack` (1.5e-11), and within
    /// `3 slack` and the stored point's rounding (3.7e-10).
    #[test]
    fn a_kept_plane_far_from_the_origin_is_kept_to_its_coordinates_rounding() {
        // 2^-31, a step of a coordinate from 2^21 to 2^22; 2^-10; 2^20
        let step = 1.0 / 2_147_483_648.0;
        let size = 1.0 / 1024.0;
        let o = p(3.0 * 1_048_576.0, 1_048_576.0, 0.0);
        let planes = [plane(o, Vec3::new(1.0, -3.0, 0.0).unitize().unwrap())];
        let chord = Vec3::new(3.0, 1.0, 0.0) * (0.25 * size);
        let pairs = [(o, o), (o + chord, o + chord * 1.5)];
        let kept = super::decide(&pairs, &planes, o, Vec3::Z, RailFit::Scale, size).unwrap();
        let (k1, k2) = (kept.sizing.k1, kept.sizing.k2);
        assert!(
            (k1 - 1.5).abs() <= 1e-12 && (k2 - 1.5).abs() <= 1e-12,
            "{k1} {k2}"
        );
        let slack = 2.0 * FLAT * size * 2.5;
        let m = kept.map();
        for (g, r) in pairs {
            let miss = m.apply(g).distance(r);
            assert!(miss <= slack + 4.0 * FLAT * size + stored(r), "{miss:e}");
        }
        let x = o + Vec3::new(3.0, 1.0, 0.0) * step;
        // in the plane, to the last bit of its normal
        assert!(planes[0].height(x).abs() <= f64::EPSILON * step, "{x:?}");
        let moved = m.apply(x);
        assert_eq!(moved.y, o.y + 1.5 * step, "{moved:?}");
        let off = planes[0].height(moved).abs();
        let half_a_step = 0.5 * step / 10.0_f64.sqrt();
        assert!((off - half_a_step).abs() <= 1e-3 * half_a_step, "{off:e}");
        assert!(off > 3.0 * slack, "{off:e} against {:e}", 3.0 * slack);
        assert!(off <= 3.0 * slack + stored(moved), "{off:e}");
    }

    /// Sizes the move cannot carry within the tolerance turn the station (module docs, "A large
    /// size"), on the plane x = 0 with the loft along y and a loft's size of 10 (a tolerance of
    /// 1e-8): a chord of 1.2e-5 along z sized to 6 (5e5 times) is kept and lands; sized to 15
    /// (1.25e6 times, past the 7.5e5 a reach of 15 carries) the station is turned.
    #[test]
    fn sizes_the_move_cannot_carry_turn_the_station() {
        let o = p(0.0, 0.0, 0.0);
        let x0 = [plane(o, Vec3::X)];
        for (r, kept) in [(p(0.0, 0.0, 6.0), true), (p(0.0, 0.0, 15.0), false)] {
            let pairs = [(o, o), (p(0.0, 0.0, 1.2e-5), r)];
            let got = guarantee_holds(&pairs, &x0, p(1.0, 0.0, 1.0), Vec3::Y, RailFit::Scale, SIZE);
            assert_eq!(got, kept, "to {r:?}");
        }
    }

    /// A guided point a hair off the kept plane x = 0 its rail lies in, within the tolerance
    /// `side_planes` keeps a plane to (1e-8 for a loft's size of 10), keeps the plane (module
    /// docs, "Why it lands"): the rails' chord (0, 0, 3) to (0, 0, 6) sizes the station 2
    /// along z, and the way across the plane, which neither chord runs, takes that size scaled
    /// and keeps 1 stretched. So (h, 0, 3) lands at (2 h, 0, 6) scaled, `2 h` off its rail's
    /// point and within `slack` (`2e-8 * 3`), and at (h, 0, 6) stretched; the plane maps into
    /// itself either way. A point 2.5e-8 off, past twice the tolerance, runs that way and turns.
    #[test]
    fn a_guided_point_a_hair_off_a_kept_plane_keeps_it() {
        let o = p(0.0, 0.0, 0.0);
        let x0 = [plane(o, Vec3::X)];
        let r = p(0.0, 0.0, 6.0);
        let middle = p(1.0, 0.0, 1.0);
        for h in [0.9e-8, 1.5e-8] {
            let g = p(h, 0.0, 3.0);
            let pairs = [(o, o), (g, r)];
            for (fit, x) in [(RailFit::Scale, 2.0 * h), (RailFit::Stretch, h)] {
                assert!(
                    guarantee_holds(&pairs, &x0, middle, Vec3::Y, fit, SIZE),
                    "{h} {fit:?}: turned"
                );
                let m = station_map(&pairs, &x0, middle, Vec3::Y, fit, SIZE).unwrap();
                assert_eq!(m.apply(g).distance(p(x, 0.0, 6.0)), 0.0, "{:?}", m.apply(g));
                assert_eq!(m.apply(p(0.0, 4.0, -7.0)).x, 0.0, "{h} {fit:?}: left x = 0");
            }
        }
        let pairs = [(o, o), (p(2.5e-8, 0.0, 3.0), r)];
        assert!(!guarantee_holds(
            &pairs,
            &x0,
            middle,
            Vec3::Y,
            RailFit::Scale,
            SIZE
        ));
    }

    /// Two kept planes through the loft's line y, x = 0 and the plane of normal (1, 0, t),
    /// crossing at about `t` rad, a rail along y and one in x = 0 taking the guided point
    /// (0, 0, 3) to (0, 0, 4.5): the station is scaled 1.5 about the origin and keeps both
    /// planes at every angle. At 9e-4 the planes cross too closely to be sized along each
    /// (`crosses_well`), at 1e-3 they cross well but cannot carry a size of 1.5 (`sizes_well`
    /// asks about 1.2e-3), at 1e-2 they can: the first two are sized along x = 0 and its normal,
    /// the third along each plane, and all three keep the planes, so keeping does not jump
    /// back and forth with the angle.
    #[test]
    fn planes_crossing_at_a_small_angle_keep_a_station_at_every_angle() {
        let o = p(0.0, 0.0, 0.0);
        let g = p(0.0, 0.0, 3.0);
        let pairs = [(o, o), (g, p(0.0, 0.0, 4.5))];
        for t in [9e-4, 1e-3, 1e-2] {
            let planes = [
                plane(o, Vec3::X),
                plane(o, Vec3::new(1.0, 0.0, t).unitize().unwrap()),
            ];
            assert!(
                guarantee_holds(
                    &pairs,
                    &planes,
                    p(1.0, 0.0, 1.0),
                    Vec3::Y,
                    RailFit::Scale,
                    SIZE
                ),
                "{t}: turned"
            );
            // sized along planes crossing at 1e-2 the move rounds to about `4 EPSILON 3 / t^2`,
            // 2.7e-11, so the values are asked to 1e-10 (the tolerance is 1e-8)
            let m = super::kept_map(&pairs, &planes, o, Vec3::Y, RailFit::Scale, SIZE).unwrap();
            let miss = m.apply(g).distance(pairs[1].1);
            assert!(miss <= 1e-10, "{t}: {:?}", m.apply(g));
            // (-2t, 5, 2) lies in the second plane and goes to (-3t, 5, 3), still in it
            let x = m.apply(p(-2.0 * t, 5.0, 2.0));
            assert!(x.distance(p(-3.0 * t, 5.0, 3.0)) <= 1e-10, "{t}: {x:?}");
            assert!(planes[1].height(x).abs() <= 1e-10, "{t}: {x:?}");
        }
    }

    /// Values the decision cannot use keep nothing, and nothing panics: a loft's size of zero,
    /// negative or not finite, a plane's normal of no length, a loft's direction of no length,
    /// a point not finite.
    #[test]
    fn values_the_decision_cannot_use_keep_nothing() {
        let o = p(0.0, 0.0, 0.0);
        let x0 = [plane(o, Vec3::X)];
        let two = [(o, o), (p(2.0, 0.0, 3.0), p(3.0, 0.0, 6.0))];
        let one = [(p(0.0, 0.0, 8.0), p(0.0, 1.0, 4.5))];
        let middle = p(6.0, 0.0, 0.0);
        for pairs in [&two[..], &one[..]] {
            assert!(super::decide(pairs, &x0, middle, Vec3::Y, RailFit::Scale, SIZE).is_some());
            for size in [0.0, -1.0, f64::NAN, f64::INFINITY] {
                assert!(
                    super::decide(pairs, &x0, middle, Vec3::Y, RailFit::Scale, size).is_none(),
                    "a loft's size of {size} kept a plane"
                );
            }
            let flat = [plane(o, Vec3::ZERO)];
            assert!(super::decide(pairs, &flat, middle, Vec3::Y, RailFit::Scale, SIZE).is_none());
            for dir in [Vec3::ZERO, Vec3::new(f64::NAN, 1.0, 0.0)] {
                assert!(
                    super::decide(pairs, &x0, middle, dir, RailFit::Scale, SIZE).is_none(),
                    "a direction {dir:?} kept a plane"
                );
            }
        }
        let lost = [(o, o), (p(f64::NAN, 0.0, 3.0), p(3.0, 0.0, 6.0))];
        assert!(super::decide(&lost, &x0, middle, Vec3::Y, RailFit::Scale, SIZE).is_none());
        assert!(super::decide(&one, &[], middle, Vec3::Y, RailFit::Scale, SIZE).is_none());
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

    /// A caller's direction within the unit-length check but not a unit vector to the last bit
    /// (from a review): the kept plane x = 0, a loft's size of 10, the direction
    /// (0, 1 + 4e-10, 0), both guided points staying on their rails, the origin and
    /// (0, 1, 2e-5). Read with that direction the chord's part across it is (0, -8e-10, 2e-5),
    /// 2e-5 long (above the turn's 1e-5), but the chord measures it -2e-5, so the turn refused
    /// "come together". Taken as its unit vector the direction is y, the chord runs 2e-5 across
    /// it, and the station is kept in place, as with y itself.
    #[test]
    fn a_callers_direction_a_hair_off_unit_length_moves_as_its_unit_vector() {
        let o = p(0.0, 0.0, 0.0);
        let x0 = [plane(o, Vec3::X)];
        let g = p(0.0, 1.0, 2e-5);
        let pairs = [(o, o), (g, g)];
        let line = SectionCurve {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 1.0, 2e-5, 1.0], [0.0, 3.0, 1.0, 1.0]],
        };
        for dir in [Vec3::Y, Vec3::new(0.0, 1.0 + 4e-10, 0.0)] {
            for fit in [RailFit::Scale, RailFit::Stretch] {
                let got =
                    move_rail_station(std::slice::from_ref(&line), &pairs, o, dir, fit, SIZE, &x0);
                let Ok(moved) = got else {
                    unreachable!("{dir:?} {fit:?}: {got:?}");
                };
                let [curve] = &moved[..] else {
                    unreachable!("{dir:?} {fit:?}: {moved:?}");
                };
                for (a, b) in curve.points.iter().zip(&line.points) {
                    let off = p(a[0], a[1], a[2]).distance(p(b[0], b[1], b[2]));
                    assert!(off <= 1e-12, "{dir:?} {fit:?}: {a:?} for {b:?}");
                }
            }
        }
    }
}
