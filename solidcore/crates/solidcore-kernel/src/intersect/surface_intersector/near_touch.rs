//! Not upstream (solidcraft#38717): how two surfaces pass each other where they are parallel
//! and touch, or miss touching by a hair.

use std::cell::RefCell;

use super::p1::{SrfIndex, SurfaceIntersector, TsectId};
use super::singular_splits::{branch_lines, form_difference};
use super::tangent_tracer::{TangentTracer, CONTACT_GAP};
use crate::curve::curve::p6::DropPointCaches;
use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::{ignored, Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector3d::sqrt;
use crate::kernel::Kernel;
use crate::math::{det, max2, min2, Point2, Point3, Vec3, PI};
use crate::nurbs::knots::Side;
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::Surface;

const OP_WAYS: &str = "intersect::surface_intersector::check_ways_out";

/// The widest gap a trace could take for a touch, as a multiple of the tolerance: its points
/// lie halfway across, and each is then within the tolerance of both surfaces. (A hair over 2:
/// a drawn gap is often a round number, and one on the limit is better followed.)
pub(super) const NEAR_CONTACT_GAP: f64 = 2.001;

/// How near one of the limits of [`passing`], over the limit, a gap may be found on either side of
/// it: over what rounding does to a gap (a part in 10⁹ at the least of them).
const ON_LIMIT: f64 = 1.0e-6;

/// The radius (mm) under which a branch turning back at a near touch is no edge: the most an
/// edge of unit speed may need of `AssertValid`'s radius test (14), whose tolerance is the
/// curve's size over its parameter length, over 10⁴.
const SHARPEST_TURN: f64 = 1.0e-4;

/// The least turning radius, as a part of the distance from the near touch to the turn, that a
/// trace's steps can follow.
const NARROWEST_TURN: f64 = 1.0e-3;

/// How far from a near touch, in distances from it to the branches' turns, a start point can be
/// off the curve it is on by more than the tolerance along the surfaces.
const FURTHEST_BESIDE: f64 = 100.0;

/// Half the least angle (radians) at which the branches may cross, further out, to be followed
/// here. Under it (a third of a degree between them) the faces they bound are so thin that the
/// operation tells them apart no better however they are traced, and the trace is left alone.
const NARROWEST_CROSSING: f64 = 3.0e-3;

/// How far from a touch, over the surfaces' radius of curvature, its branches are still taken
/// for the two lines through it.
const FURTHEST_WAY: f64 = 0.1;

/// The angle (radians) under which the two lines at a touch are one curve of contact's.
const ONE_LINE: f64 = 1.0e-4;

/// The widest angle (radians) between the surfaces at a start point sought beside a near touch.
const WIDEST_BESIDE: f64 = 10.0 * PI / 180.0;

/// How two surfaces pass each other at a point where they are parallel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Passing {
    /// They touch, or the branches of the intersection turn back there too sharply to be told
    /// from the two lines through a touch: the branches meet at a node.
    Touch,
    /// They do not touch, but nearly: the branches pass each other.
    Apart,
    /// Too far apart for a trace to confuse the branches, or too far for a node where they
    /// turn too sharply to be followed: nothing special is done.
    Clear,
}

/// What was decided about one place where the surfaces are parallel.
#[derive(Clone, Copy, Debug)]
pub(super) struct Place {
    at: Point3,
    uvs: [Point2; 2],
    /// The gap is no wider than a touch's ([`CONTACT_GAP`]).
    touch: bool,
    /// The gap is on one of the limits ([`ON_LIMIT`]).
    on_limit: bool,
    pub(super) passing: Passing,
}

impl Place {
    /// Whether the branches meet there, at a touch or at a near touch taken for one.
    pub(super) fn is_node(&self) -> bool {
        self.touch || self.passing == Passing::Touch
    }
}

/// The places of one intersection where the surfaces are parallel and near, a gap on a limit
/// decided once.
///
/// A gap at one of the limits is found on either side of it, by rounding, from one step to the
/// next. A trace that crossed at the place as at a touch and another that went round it then ran
/// along the same branch, and the result was both bodies, whole (a bar 5e-7 past a cylinder's
/// side, a tenth of the tolerance).
#[derive(Clone, Debug, Default)]
pub(crate) struct Places(RefCell<Vec<Place>>);

impl Places {
    /// The place within `tol` of `at` whose gap is on a limit, as it was decided.
    pub(super) fn decided(&self, at: Point3, tol: f64) -> Option<Place> {
        let places = self.0.borrow();
        let mut on_limit = places.iter().filter(|p| p.on_limit);
        on_limit.find(|p| p.at.distance(at) <= tol).copied()
    }

    /// The place at the surfaces' parallel point `uvs`.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    pub(super) fn at(
        &self,
        k: &Kernel,
        s: [&Surface; 2],
        domains: [Extent2d; 2],
        tol: f64,
        uvs: [Point2; 2],
    ) -> Result<Place> {
        let at = s[0].evaluate_point(k, uvs[0])?;
        let gap = at.distance(s[1].evaluate_point(k, uvs[1])?);
        let on_limit = [CONTACT_GAP, 1.0, NEAR_CONTACT_GAP]
            .iter()
            .any(|limit| (gap - limit * tol).abs() <= ON_LIMIT * limit * tol);
        if let Some(place) = self.decided(at, tol).filter(|_| on_limit) {
            return Ok(place);
        }
        let place = Place {
            at,
            uvs,
            touch: gap <= CONTACT_GAP * tol,
            on_limit,
            passing: passing(k, s, domains, tol, uvs)?,
        };
        let mut places = self.0.borrow_mut();
        let known = |p: &Place| p.at.distance(at) <= tol && p.on_limit == on_limit;
        if gap <= 1.1 * NEAR_CONTACT_GAP * tol && !places.iter().any(known) {
            places.push(place);
        }
        Ok(place)
    }
}

/// Where the two branches of the intersection turn back beside a near touch.
#[derive(Clone, Copy, Debug)]
struct Turn {
    /// The distance from the near touch to each branch's turn.
    away: f64,
    /// The branches' radius of curvature at their turns, over `away`: the square of the
    /// tangent of the angle at which they leave `axis` further out.
    narrow: f64,
    /// The unit direction from the near touch to one of the turns, the other's opposite.
    axis: Vec3,
    /// How fast the surfaces part across a branch, over the distance from the near touch: `√(p q)`.
    steep: f64,
    /// The larger of `p` and `q`, the most the surfaces curve apart.
    bend: f64,
}

/// The [`Turn`] of the branches beside the surfaces' parallel point `uvs`, to second order:
/// with `g` their separation there and `p` and `-q` the eigenvalues of the difference of their
/// second fundamental forms, the surfaces are `g - (p s² - q t²) / 2` apart, 0 along the two
/// branches of a hyperbola. `None` where the eigenvalues have one sign.
fn turn_at(
    k: &Kernel,
    tracer: &TangentTracer<'_>,
    s: [&Surface; 2],
    uvs: [Point2; 2],
) -> Result<Option<Turn>> {
    let x = [uvs[0].x, uvs[0].y, uvs[1].x, uvs[1].y];
    let Some(([u, v], [a, b, c])) = form_difference(k, tracer, &x)? else {
        return Ok(None);
    };
    let normal = s[0].evaluate_normal(k, uvs[0], Side::Left, Side::Left)?;
    let n = u.cross(v);
    let n = if n.dot(normal) < 0.0 { -n } else { n };
    let gap = (s[1].evaluate_point(k, uvs[1])? - s[0].evaluate_point(k, uvs[0])?).dot(n);
    let (mean, half) = ((a + c) / 2.0, sqrt((a - c) * (a - c) / 4.0 + b * b));
    let (p, q) = (mean + half, half - mean);
    if !(p > 0.0 && q > 0.0) {
        return Ok(None);
    }
    // the direction of the eigenvalue p, and square to it that of -q
    let (sin, cos) = det::sin_cos(0.5 * det::atan2(2.0 * b, a - c));
    let (along, across, axis) = if gap > 0.0 {
        (p, q, u * cos + v * sin)
    } else {
        (q, p, v * cos - u * sin)
    };
    let away = sqrt(2.0 * gap.abs() / along);
    Ok(Some(Turn {
        away,
        narrow: along / across,
        axis,
        steep: sqrt(p * q),
        bend: max2(p, q),
    }))
}

/// [`Passing`] of the surfaces `s` at their parallel point `uvs`, for the tolerance `tol`.
///
/// # Errors
///
/// Those of the evaluations.
fn passing(
    k: &Kernel,
    s: [&Surface; 2],
    domains: [Extent2d; 2],
    tol: f64,
    uvs: [Point2; 2],
) -> Result<Passing> {
    let gap = s[0]
        .evaluate_point(k, uvs[0])?
        .distance(s[1].evaluate_point(k, uvs[1])?);
    if gap > NEAR_CONTACT_GAP * tol {
        return Ok(Passing::Clear);
    }
    let touch = gap <= CONTACT_GAP * tol;
    let tracer = TangentTracer::new(s, domains, tol, 1.0);
    let Some(turn) = turn_at(k, &tracer, s, uvs)? else {
        return Ok(if touch {
            Passing::Touch
        } else {
            Passing::Apart
        });
    };
    let sharp = turn.narrow * turn.away < SHARPEST_TURN || turn.narrow < NARROWEST_TURN;
    // (the wide way round, a touch is a node all the same)
    let narrow = if touch {
        turn.narrow
    } else {
        min2(turn.narrow, 1.0 / turn.narrow)
    };
    Ok(if narrow < NARROWEST_CROSSING * NARROWEST_CROSSING {
        Passing::Clear
    } else if touch || (sharp && gap <= tol) {
        Passing::Touch
    } else if sharp {
        Passing::Clear
    } else {
        Passing::Apart
    })
}

impl SurfaceIntersector<'_> {
    /// Whether the start point `start` lies beside a touch or a near touch whose branches the
    /// found curves already run along, all four ways out of it.
    ///
    /// The surfaces are so nearly parallel there that a start point can lie far from the curve
    /// it is on, by the tolerance, and be traced again.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    pub(in crate::intersect) fn starts_beside_found_node(
        &self,
        k: &Kernel,
        start: TsectId,
        curves: &[Curve],
    ) -> Result<bool> {
        let start = self.point(start)?;
        if curves.is_empty() || start.tangent_plane_angle_rad >= WIDEST_BESIDE {
            return Ok(false);
        }
        let Some((uvs, _)) = self.parallel_near(k, &self.uv_domains, start)? else {
            return Ok(false);
        };
        let s = [
            self.surface(SrfIndex::First),
            self.surface(SrfIndex::Second),
        ];
        let tol = self.this_approx_tol_3d;
        let passing = self.places.at(k, s, self.uv_domains, tol, uvs)?.passing;
        if passing == Passing::Clear {
            return Ok(false);
        }
        let tracer = TangentTracer::new(s, self.uv_domains, tol, 1.0);
        let Some(Turn { away, axis, .. }) = turn_at(k, &tracer, s, uvs)? else {
            return Ok(false);
        };
        let far = s[0].evaluate_point(k, uvs[0])?.distance(start.crv_pos());
        if far > FURTHEST_BESIDE * away {
            return Ok(false);
        }
        let x = [uvs[0].x, uvs[0].y, uvs[1].x, uvs[1].y];
        let Some([a, b]) = branch_lines(k, &tracer, &x)? else {
            return Ok(false);
        };
        let out = max2(far, 4.0 * away);
        let reach = 0.25 * out * min2((a - b).length(), (a + b).length());
        if !near_a_curve(k, start.crv_pos(), curves, reach)? {
            return Ok(false);
        }
        // both turns (or the node they are taken for), then the four ways on from them
        let turn = if passing == Passing::Apart {
            axis * away
        } else {
            Vec3::ZERO
        };
        let turns = [turn, -turn].map(|d| (d, 0.25 * away));
        let ways = [a, -a, b, -b].map(|d| (d * out, reach));
        for (by, reach) in turns.into_iter().chain(ways) {
            let Some(at) = self.along(k, &tracer, &x, by)? else {
                return Ok(false);
            };
            if !near_a_curve(k, at, curves, reach)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether `start` is on the other branch from the traced span `from` to `to`, across a
    /// touch or a near touch no further from `from` and from `start` than the span is long.
    ///
    /// The test of the span takes a point as far off it as half its length: past a touch, that
    /// is the other branch too.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    pub(super) fn is_across_near_touch(
        &self,
        k: &Kernel,
        [from, to, start]: [TsectId; 3],
    ) -> Result<bool> {
        let (from, to, start) = (self.point(from)?, self.point(to)?, self.point(start)?);
        if min2(from.tangent_plane_angle_rad, start.tangent_plane_angle_rad) >= WIDEST_BESIDE {
            return Ok(false);
        }
        let Some((uvs, _)) = self.parallel_near(k, &self.uv_domains, from)? else {
            return Ok(false);
        };
        let s = [
            self.surface(SrfIndex::First),
            self.surface(SrfIndex::Second),
        ];
        let tol = self.this_approx_tol_3d;
        let passing = self.places.at(k, s, self.uv_domains, tol, uvs)?.passing;
        if passing == Passing::Clear {
            return Ok(false);
        }
        let touch = s[0].evaluate_point(k, uvs[0])?;
        let span = to.crv_pos().distance(from.crv_pos());
        let [a, b, c] = [from, to, start].map(|p| p.crv_pos() - touch);
        // (a span that ends on the touch is as long as the way to it)
        if a.length() > span + tol || c.length() > span + tol {
            return Ok(false);
        }
        let tracer = TangentTracer::new(s, self.uv_domains, tol, 1.0);
        let Some(Turn { away, axis, .. }) = turn_at(k, &tracer, s, uvs)? else {
            return Ok(false);
        };
        if passing == Passing::Apart {
            let side = |d: Vec3| d.dot(axis) > 0.0;
            return Ok(side(a) == side(b) && side(c) != side(a));
        }
        // through a node: the start's line and the span's, clear of where the two are one
        let x = [uvs[0].x, uvs[0].y, uvs[1].x, uvs[1].y];
        let Some([l, m]) = branch_lines(k, &tracer, &x)? else {
            return Ok(false);
        };
        let Some((_, n)) = l.cross(m).length_and_unit() else {
            return Ok(false);
        };
        let off = |d: Vec3, line: Vec3| d.dot(n.cross(line)).abs();
        let gone = if a.length() < b.length() { b } else { a };
        let (on, other) = if off(gone, l) < off(gone, m) {
            (l, m)
        } else {
            (m, l)
        };
        Ok(c.length() > max2(4.0 * away, 10.0 * tol) && off(c, on) > 2.0 * off(c, other))
    }

    /// Refuses crossing curves `curves` that do not run once along each of the four ways out of a
    /// near touch met on the traces. (At a touch, a node of the curves, one may be found twice:
    /// from both sides of a seam through it, the same.)
    ///
    /// One branch run along twice, and the other left out, closes loops all the same: the
    /// operation then keeps the wrong faces, and can give both bodies whole for what they share.
    ///
    /// # Errors
    ///
    /// [`IntersectFailure::WaysOutNotRunOnce`] for such curves; those of the evaluations.
    pub(in crate::intersect) fn check_ways_out(
        &self,
        k: &Kernel,
        curves: &[Curve],
        types: &[TsectCurveType],
    ) -> Result<()> {
        let places = self.places.0.borrow();
        for place in places.iter() {
            if let Some([one, other]) = self.ways_out(k, place, curves, types)? {
                let both = |wrong: fn(usize) -> bool| {
                    let mut ways = one.iter().zip(&other);
                    ways.any(|(a, b)| a.zip(*b).is_some_and(|(a, b)| wrong(a) && wrong(b)))
                };
                if both(|n| n == 0) || both(|n| n > 1) {
                    return Err(SolidError::intersect(
                        OP_WAYS,
                        IntersectFailure::WaysOutNotRunOnce,
                    ));
                }
            }
        }
        Ok(())
    }

    /// How many of the crossing curves run along each of the four ways out of `place`, at two
    /// distances from it (a way on which one curve ends and the next begins at the one has a
    /// single curve at the other); `None` for a way that leaves the domains there. `None` for a
    /// place no two branches leave, or one the bodies are too small beside for the branches to be
    /// told apart by the tolerance.
    #[allow(clippy::type_complexity)] // four counts at two distances
    fn ways_out(
        &self,
        k: &Kernel,
        place: &Place,
        curves: &[Curve],
        types: &[TsectCurveType],
    ) -> Result<Option<[[Option<usize>; 4]; 2]>> {
        if place.touch || place.passing == Passing::Clear {
            return Ok(None);
        }
        let s = [
            self.surface(SrfIndex::First),
            self.surface(SrfIndex::Second),
        ];
        let tol = self.this_approx_tol_3d;
        let tracer = TangentTracer::new(s, self.uv_domains, tol, 1.0);
        let Some(turn) = turn_at(k, &tracer, s, place.uvs)? else {
            return Ok(None);
        };
        let x = [
            place.uvs[0].x,
            place.uvs[0].y,
            place.uvs[1].x,
            place.uvs[1].y,
        ];
        let Some([a, b]) = branch_lines(k, &tracer, &x)? else {
            return Ok(None);
        };
        let apart = min2((a - b).length(), (a + b).length());
        // a curve within the tolerance of both surfaces lies within a sixteenth of the way
        // between the branches of its own
        let near = max2(4.0 * turn.away, sqrt(16.0 * tol / (turn.steep * apart)));
        let furthest = 1.5 * near * turn.bend;
        if furthest.is_nan() || furthest >= FURTHEST_WAY {
            return Ok(None);
        }
        let mut counts = [[None; 4]; 2];
        for (row, out) in counts.iter_mut().zip([near, 1.5 * near]) {
            let reach = 0.25 * out * apart;
            for (count, way) in row.iter_mut().zip([a, -a, b, -b]) {
                let mut inside = true;
                for side in [-2.0 * reach, 2.0 * reach] {
                    inside &= self.is_inside(k, &tracer, &x, way * out + turn.axis * side)?;
                }
                let Some(at) = self.along(k, &tracer, &x, way * out)?.filter(|_| inside) else {
                    continue;
                };
                let mut run = 0;
                for (curve, kind) in curves.iter().zip(types) {
                    let crossing =
                        matches!(kind, TsectCurveType::Crossing | TsectCurveType::NearTangent);
                    if crossing && near_a_curve(k, at, core::slice::from_ref(curve), reach)? {
                        run += 1;
                    }
                }
                *count = Some(run);
            }
        }
        Ok(Some(counts))
    }

    /// Whether `by` from the surfaces' parallel point `x` is within both domains.
    fn is_inside(
        &self,
        k: &Kernel,
        tracer: &TangentTracer<'_>,
        x: &[f64; 4],
        by: Vec3,
    ) -> Result<bool> {
        let Some([du1, dv1, du2, dv2]) = tracer.drop_dir(k, x, by)? else {
            return Ok(false);
        };
        let [u1, v1, u2, v2] = *x;
        let [one, two] = &self.uv_domains;
        Ok(one.contains_point(Point2::new(u1 + du1, v1 + dv1), 0.0)
            && two.contains_point(Point2::new(u2 + du2, v2 + dv2), 0.0))
    }

    /// The direction of travel, within a right angle of `came`, of the branch through the
    /// touch at `uvs` that lies nearest to `came`; `None` where no two branches cross.
    pub(super) fn branch_along(
        &self,
        k: &Kernel,
        uvs: [Point2; 2],
        came: Vec3,
    ) -> Result<Option<Vec3>> {
        let s = [
            self.surface(SrfIndex::First),
            self.surface(SrfIndex::Second),
        ];
        let tracer = TangentTracer::new(s, self.uv_domains, self.this_approx_tol_3d, 1.0);
        let x = [uvs[0].x, uvs[0].y, uvs[1].x, uvs[1].y];
        let Some([a, b]) = branch_lines(k, &tracer, &x)? else {
            return Ok(None);
        };
        // (along a curve of contact both lines are the curve's, to rounding)
        if min2((a - b).length(), (a + b).length()) < ONE_LINE {
            return Ok(None);
        }
        let d = if a.dot(came).abs() < b.dot(came).abs() {
            b
        } else {
            a
        };
        Ok(Some(if d.dot(came) < 0.0 { -d } else { d }))
    }

    /// The point midway between the surfaces, `by` from their parallel point `x`.
    fn along(
        &self,
        k: &Kernel,
        tracer: &TangentTracer<'_>,
        x: &[f64; 4],
        by: Vec3,
    ) -> Result<Option<Point3>> {
        let Some([du1, dv1, du2, dv2]) = tracer.drop_dir(k, x, by)? else {
            return Ok(None);
        };
        let [u1, v1, u2, v2] = *x;
        let to = [
            Point2::new(u1 + du1, v1 + dv1),
            Point2::new(u2 + du2, v2 + dv2),
        ];
        let a = ignored(self.surface(SrfIndex::First).evaluate_point(k, to[0]))?;
        let b = ignored(self.surface(SrfIndex::Second).evaluate_point(k, to[1]))?;
        Ok(a.zip(b).map(|(a, b)| (a + b) / 2.0))
    }
}

/// Whether one of `curves` passes within `reach` of `at`.
fn near_a_curve(k: &Kernel, at: Point3, curves: &[Curve], reach: f64) -> Result<bool> {
    let mut caches = DropPointCaches::default();
    for (i, curve) in curves.iter().enumerate() {
        let ivl = curve.natural_interval();
        let op = SolverOperation::Intersect;
        let drop = curve.drop_point_in(k, &ivl, at, None, reach, None, op, &mut caches, i)?;
        if drop.success && drop.distance < reach {
            return Ok(true);
        }
    }
    Ok(false)
}
