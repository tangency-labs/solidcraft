//! The line two walls ruled along their edge meet on (tangency-labs/solidcraft#13103).

use super::SurfaceIntersection;
use crate::curve::curve::Curve;
use crate::error::{ignored, Result};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::surface::surface::exact_pieces::certified_lift;
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

/// How far apart, in degrees, the normals of two faces may lean at their edge for the marched
/// intersection of their offsets to lose the way: the walls of a drawn outline (a letter's
/// curves) seldom meet more tangent than their points are rounded to.
pub(super) const NEARLY_TANGENT_DEGREES: f64 = 4.0;

/// The sine of [`NEARLY_TANGENT_DEGREES`], rounded up.
const NEARLY_TANGENT_SINE: f64 = 0.07;

/// The sine of the angle under which two walls have one tangent line in the section: over the
/// millimetre around the edge they part by less than any tolerance, and rounding alone would say
/// where their lines cross.
const ONE_LINE_SINE: f64 = 1e-6;

/// The steps a crossing in the section may take. Each solves the walls' tangent lines there, so
/// a handful are enough where they cross at all.
const STEPS: usize = 12;

/// One wall in the section across the edge: its foot, the unit way it runs on there, and the
/// ruling through the foot, as the parameters and the points of its ends.
struct Foot {
    at: Point3,
    way: Vec3,
    ends: [Point2; 2],
    ruling: [Point3; 2],
}

impl Foot {
    /// The ruling's straight trim between the heights `low` and `high` over `from` along `along`.
    fn trim(&self, from: Point3, along: Vec3, [low, high]: [f64; 2]) -> Result<Curve> {
        let [x, y] = self.ruling.map(|q| (q - from).dot(along));
        let [start, end] = self.ends;
        let at = |height: f64| {
            let share = (height - x) / (y - x);
            Point3::new(
                start.x + (end.x - start.x) * share,
                start.y + (end.y - start.y) * share,
                0.0,
            )
        };
        Ok(Curve::from(BSplineCurve::create_line_segment(
            2,
            at(low),
            at(high),
        )?))
    }
}

/// The foot of `p` on `wall`, for a wall ruled along the unit `along` there.
fn foot(
    k: &Kernel,
    wall: &Surface,
    domain: &Extent2d,
    along: Vec3,
    p: Point3,
    guess: &mut Option<Point2>,
) -> Result<Option<Foot>> {
    let options = DropPointOptions {
        guess_uv: *guess,
        ..DropPointOptions::default()
    };
    let drop = wall.drop_point::<NoObject>(k, p, domain, &options)?;
    if !drop.success {
        return Ok(None);
    }
    let uv = drop.result_uv;
    *guess = Some(uv);
    let (at, du, dv) = wall.evaluate_1st_derivatives(k, uv, true, true)?;
    let normal = du.cross(dv);
    let square = normal.dot(normal);
    if square <= 0.0 || !square.is_finite() {
        return Ok(None);
    }
    // the parameters' rates along the edge, and the reach of the domain that way
    let rate = Point2::new(
        along.cross(dv).dot(normal) / square,
        du.cross(along).dot(normal) / square,
    );
    let mut reach = [f64::NEG_INFINITY, f64::INFINITY];
    for (x, rate, low, high) in [
        (uv.x, rate.x, domain.min.x, domain.max.x),
        (uv.y, rate.y, domain.min.y, domain.max.y),
    ] {
        // (a rate that rounding leaves across the ruling moves nothing over the domain)
        if rate.abs() * (high - low).abs() <= 1e-12 * (high - low).abs().max(1.0) {
            continue;
        }
        let (a, b) = ((low - x) / rate, (high - x) / rate);
        reach = [reach[0].max(a.min(b)), reach[1].min(a.max(b))];
    }
    if !reach.iter().all(|t| t.is_finite()) {
        return Ok(None);
    }
    let ends = reach.map(|t| Point2::new(uv.x + rate.x * t, uv.y + rate.y * t));
    let level = normal.cross(along);
    let length = level.length();
    if length <= 0.5 * square.sqrt() {
        return Ok(None);
    }
    let [from, to] = ends;
    Ok(Some(Foot {
        at,
        way: level * (1.0 / length),
        ends,
        ruling: [wall.evaluate_point(k, from)?, wall.evaluate_point(k, to)?],
    }))
}

/// Where two walls meet: the line through `at` along the unit `along` over the heights `span`,
/// the length both walls have, and the walls' feet there.
pub(super) struct Meeting {
    at: Point3,
    along: Vec3,
    span: [f64; 2],
    feet: [Foot; 2],
}

impl Meeting {
    /// The line itself.
    pub(super) fn line(&self) -> Result<Curve> {
        let [low, high] = self.span.map(|t| self.at + self.along * t);
        Ok(Curve::from(BSplineCurve::create_line_segment(
            3, low, high,
        )?))
    }

    /// The line with its trims on both `walls`, each proved on its wall within `tolerance`;
    /// `None` where one is not.
    pub(super) fn section(
        &self,
        k: &Kernel,
        walls: [&Surface; 2],
        tolerance: f64,
    ) -> Result<Option<SurfaceIntersection>> {
        let line = self.line()?;
        // The steps stopped at measured feet; the trims are proved here.
        let mut trims = Vec::new();
        let mut worst = 0.0_f64;
        for (wall, on) in walls.into_iter().zip(&self.feet) {
            let trim = on.trim(self.at, self.along, self.span)?;
            let whole = line.natural_interval();
            let lift = certified_lift(k, wall, &trim, &line, whole, tolerance);
            let Some(lift) = ignored(lift)? else {
                return Ok(None);
            };
            worst = worst.max(lift);
            trims.push(Some(trim));
        }
        let mut trims = trims.into_iter();
        Ok(Some(SurfaceIntersection {
            curves_3d: vec![line],
            surface1_uv_curves: trims.by_ref().take(1).collect(),
            surface2_uv_curves: trims.collect(),
            curve_types: vec![TsectCurveType::Crossing],
            deviations: vec![worst],
        }))
    }
}

/// The line two `walls` meet on near `at`, the middle of their straight edge along the unit
/// `along`, for walls that are both ruled that way: the moved sides of an extruded outline. Where
/// the walls meet nearly tangent, their intersection crosses at so small an angle that marching
/// it loses the branch; in the section across the edge it is one crossing of two curves, taken
/// nearest the edge. `None` where a wall is not ruled along the edge, or the curves do not come
/// within a quarter of `tolerance` there.
///
/// # Errors
///
/// Those of the drops and evaluations.
pub(super) fn ruled_walls_meeting(
    k: &Kernel,
    [first, second]: [&Surface; 2],
    [on_first, on_second]: [&Extent2d; 2],
    at: Point3,
    along: Vec3,
    tolerance: f64,
) -> Result<Option<Meeting>> {
    let level = |v: Vec3| v - along * v.dot(along);
    let mut p = at;
    let mut guesses = [None, None];
    let mut found = None;
    let mut reach = 0.0_f64;
    let mut one_foot = false;
    let near = tolerance / 4.0;
    for step in 0..STEPS {
        let [on_a, on_b] = &mut guesses;
        let Some(a) = foot(k, first, on_first, along, p, on_a)? else {
            return Ok(None);
        };
        let Some(b) = foot(k, second, on_second, along, p, on_b)? else {
            return Ok(None);
        };
        if step == 0 {
            // walls that both moved as far come apart by a part of the move only; one that moved
            // past the other meets it far from the edge, on a side other rules choose
            let moved = level(a.at - at).length().min(level(b.at - at).length());
            let apart = level(b.at - a.at).length();
            if apart > NEARLY_TANGENT_SINE * moved + tolerance {
                return Ok(None);
            }
            // the feet of the edge lie either side of the crossing, apart along the walls: it is
            // as near to them as they are to each other, but for the walls' bend
            reach = 10.0 * apart.max(tolerance);
            // each wall's foot of the edge is where that wall alone would put the moved edge:
            // as near as this, the middle of the two is within the tolerance of both
            one_foot = apart <= 2.0 * tolerance;
        }
        let close = level(a.at - p).length() <= near && level(b.at - p).length() <= near;
        // the walls' tangent lines in the section, crossed. Walls that run on into each other have
        // one line there, or lines whose crossing only the walls' rounding places: the middle of
        // the feet is on both, and stands for the crossing only where the edge's own feet are one
        // point within the tolerance. Farther apart it would be a point on both walls beside
        // their edge, and the meeting is left alone.
        let apart = level(b.at - a.at);
        let sine = a.way.cross(b.way).dot(along);
        let middle = (a.at + b.at) * 0.5;
        let on = apart.cross(b.way).dot(along) / sine;
        let next = if sine.abs() > ONE_LINE_SINE && on.abs() <= reach {
            a.at + a.way * on
        } else if one_foot {
            middle
        } else {
            return Ok(None);
        };
        let next = at + level(next - at);
        // At a small angle a point close to both walls may still lie far along them from where
        // they cross, which is where the caps' edges end. The step left to take is that distance,
        // the gap over the angle's sine: only a point where it is nothing is the crossing.
        let still = level(next - p).length() <= 1e-3 * near;
        if close && still {
            found = Some((p, a, b));
            break;
        }
        p = next;
    }
    let Some((p, a, b)) = found else {
        return Ok(None);
    };
    let mut span = [f64::NEG_INFINITY, f64::INFINITY];
    for wall in [&a, &b] {
        if wall
            .ruling
            .iter()
            .any(|q| level(*q - p).length() > tolerance)
        {
            return Ok(None);
        }
        let [x, y] = wall.ruling.map(|q| (q - p).dot(along));
        span = [span[0].max(x.min(y)), span[1].min(x.max(y))];
    }
    let [low, high] = span;
    if high - low <= tolerance || !(high - low).is_finite() {
        return Ok(None);
    }
    Ok(Some(Meeting {
        at: p,
        along,
        span,
        feet: [a, b],
    }))
}
