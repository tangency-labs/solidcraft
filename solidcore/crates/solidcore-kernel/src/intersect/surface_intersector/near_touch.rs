//! Not upstream (solidcraft#38717): how two surfaces pass each other where they are parallel
//! and touch, or miss touching by a hair.

use super::p1::{SrfIndex, SurfaceIntersector, TsectId, TsectPnt};
use super::singular_splits::{branch_lines, form_difference};
use super::tangent_tracer::{TangentTracer, CONTACT_GAP};
use crate::curve::curve::p6::DropPointCaches;
use crate::curve::curve::Curve;
use crate::error::{ignored, Result};
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector3d::sqrt;
use crate::kernel::Kernel;
use crate::math::{det, max2, min2, Point2, Point3, Vec3, PI};
use crate::nurbs::knots::Side;
use crate::surface::surface::Surface;

/// The widest gap a trace could take for a touch, as a multiple of the tolerance: its points
/// lie halfway across, and each is then within the tolerance of both surfaces.
pub(super) const NEAR_CONTACT_GAP: f64 = 2.0;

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
    }))
}

/// [`Passing`] of the surfaces `s` at their parallel point `uvs`, for the tolerance `tol`.
///
/// # Errors
///
/// Those of the evaluations.
pub(super) fn passing(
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
        let passing = passing(k, s, self.uv_domains, tol, uvs)?;
        if passing == Passing::Clear {
            return Ok(false);
        }
        if ends_along(k, curves, start, tol)? {
            return Ok(true);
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
        let passing = passing(k, s, self.uv_domains, tol, uvs)?;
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

/// Whether one of `curves` ends at `start` and leaves it the way a trace from there would.
fn ends_along(k: &Kernel, curves: &[Curve], start: &TsectPnt, tol: f64) -> Result<bool> {
    for curve in curves {
        let ivl = curve.natural_interval();
        for (end, sense) in [(ivl.min(), 1.0), (ivl.max(), -1.0)] {
            let at = curve.evaluate_point(k, end)?;
            if at.distance(start.crv_pos()) > tol {
                continue;
            }
            let on = curve.evaluate_point(k, end + sense * 1.0e-3 * ivl.length())? - at;
            if on.dot(start.crv_deriv()) > 0.0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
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
