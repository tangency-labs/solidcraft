//! (not upstream, tangency-labs/solidcraft#40787) Walls of a loft round a bend that pass through
//! each other.
//!
//! Between sections in parallel planes two straight walls that cross do so at one station, where
//! the outline crosses itself, and `api_surfaces` looks for that. Between sections whose planes
//! turn, the points of one station do not lie in a plane, and the walls meet at different stations
//! of each. So here a line along one wall is held against the other wall's surface: where it goes
//! through the inside of that wall, and stands off it by [`DEPTH`] or more on either side, the
//! walls pass through each other.
//!
//! Only the two walls beside a third one are compared: those are the ones that change places when
//! the wall between them narrows. A crossing is told by a point of the line on the wall's surface,
//! found by halving; where no such point is found, or a closest point cannot be, nothing is said
//! and the loft is kept.

use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::knots::Side;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

const OP: &str = "sweep::loft_bend_walls";

/// How far (mm) a line of one wall must stand off the other on both sides of where it goes through.
/// A shallower crossing cannot be seen, and the body still closes.
const DEPTH: f64 = 0.01;

/// The places along the sections at which a wall's line is held against the other wall.
const STATIONS: u32 = 64;

/// The lines of a wall that are held against the other: how far across the wall they lie, from the
/// side it shares with the wall between them. Most lie close to that side: where the two walls
/// spread from it, as in a V-groove, they cross only beside it. On the side itself the line may
/// come from beyond the other wall's rim, where it stands on nothing.
const LINES: [f64; 7] = [0.0, 0.0025, 0.01, 0.04, 0.125, 0.5, 0.875];

/// Every how many stations a line is looked at first.
const COARSE: usize = 8;

/// How often the way between two stations is halved to find where a line goes through.
const HALVINGS: u32 = 40;

/// A wall: the surface it lies on, its span along the profile, and the side of that span the wall
/// between the two shares with it (`true` for the first).
pub(super) struct Wall<'a> {
    pub(super) net: &'a BSplineSurface,
    pub(super) span: (f64, f64),
    pub(super) shared_first: bool,
}

/// Where a point stands against a wall: how far off it along its normal, and the point of the wall
/// it stands on.
#[derive(Clone, Copy)]
struct Stand {
    off: f64,
    uv: Point2,
}

/// Whether the sections lie in planes that are not all parallel. `false` where a section has no
/// plane of its own to tell.
///
/// # Errors
/// Those of evaluating the curves.
pub(super) fn sections_turn(
    k: &Kernel,
    curves_in_each_profile: &[usize],
    curves: &[Option<&Curve>],
) -> Result<bool> {
    let mut rest = curves.iter();
    let mut first: Option<Vec3> = None;
    for &count in curves_in_each_profile {
        let mut points = Vec::new();
        for curve in rest.by_ref().take(count).flatten() {
            let along = curve.natural_interval();
            for t in [along.min(), along.evaluate(0.5), along.max()] {
                points.push(curve.evaluate_point(k, t)?);
            }
        }
        let Some(normal) = plane_normal(&points) else {
            return Ok(false);
        };
        match first {
            None => first = Some(normal),
            Some(n) if n.cross(normal).length() > 1e-6 => return Ok(true),
            Some(_) => {}
        }
    }
    Ok(false)
}

/// The unit normal of the plane through the first of `points`, the one farthest from it and the one
/// farthest from their line; `None` where they lie in a line.
fn plane_normal(points: &[Point3]) -> Option<Vec3> {
    let from = *points.first()?;
    let (_, along) = points
        .iter()
        .filter_map(|p| (*p - from).length_and_unit())
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    let (_, normal) = points
        .iter()
        .filter_map(|p| along.cross(*p - from).length_and_unit())
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    Some(normal)
}

/// Whether the walls `a` and `b`, on either side of a third, pass through each other. `near` is the
/// body's tolerance.
///
/// # Errors
/// A cancellation.
pub(super) fn pass_through(k: &Kernel, a: &Wall, b: &Wall, near: f64) -> Result<bool> {
    Ok(goes_through(k, a, b, near)? || goes_through(k, b, a, near)?)
}

/// Whether a line along `wall` goes through the inside of `other` (module docs).
fn goes_through(k: &Kernel, wall: &Wall, other: &Wall, near: f64) -> Result<bool> {
    let surface = Surface::from(other.net.copy());
    let whole = other.net.natural_uv_domain();
    let domain = Extent2d::from_bounds(whole.min().x, other.span.0, whole.max().x, other.span.1);
    let own = wall.net.natural_uv_domain();
    let (lo, hi) = (own.min().x, own.max().x);
    for line in LINES {
        k.check_cancelled(OP)?;
        let across = if wall.shared_first { line } else { 1.0 - line };
        let v = wall.span.0 + (wall.span.1 - wall.span.0) * across;
        let mut guess = None;
        let mut stand_at = |share: f64| -> Result<Option<Stand>> {
            let Ok(p) = wall
                .net
                .evaluate_point(Point2::new(lo + (hi - lo) * share, v))
            else {
                return Ok(None);
            };
            let found = stand(k, &surface, &domain, p, guess, near)?;
            guess = found.map(|s| s.uv);
            Ok(found)
        };
        let mut first = Vec::new();
        for i in (0..=STATIONS).step_by(COARSE) {
            first.push(stand_at(f64::from(i) / f64::from(STATIONS))?.map(|s| s.off));
        }
        if stays_clear(&first) {
            continue;
        }
        // The stations in a row that stand on the inside of the other wall, and how far off it.
        let mut run: Vec<(f64, f64)> = Vec::new();
        for i in 0..=STATIONS {
            let share = f64::from(i) / f64::from(STATIONS);
            match stand_at(share)? {
                Some(s) => run.push((share, s.off)),
                None => {
                    if crossed(&run, &mut stand_at, near)? {
                        return Ok(true);
                    }
                    run.clear();
                }
            }
        }
        if crossed(&run, &mut stand_at, near)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a line that stands off the other wall by `offs` at a few places stays well clear of it:
/// on one side at all of them, and by over twice what it moves from any one to the next.
fn stays_clear(offs: &[Option<f64>]) -> bool {
    let Some(offs) = offs.iter().copied().collect::<Option<Vec<f64>>>() else {
        return false;
    };
    let moved = offs.windows(2).map(|pair| match pair {
        [a, b] => (b - a).abs(),
        _ => 0.0,
    });
    let most = moved.fold(0.0, f64::max);
    offs.iter().all(|off| *off > 2.0 * most) || offs.iter().all(|off| *off < -2.0 * most)
}

/// Whether the line goes through the other wall between two stations of `run` (share along the
/// sections, distance off the wall), standing off it by [`DEPTH`] or more before and after.
fn crossed(
    run: &[(f64, f64)],
    stand_at: &mut impl FnMut(f64) -> Result<Option<Stand>>,
    near: f64,
) -> Result<bool> {
    // The stretches on one side of the wall: the first and the last station, and the farthest off.
    let mut stretches: Vec<([f64; 2], f64)> = Vec::new();
    for &(share, off) in run {
        match stretches.last_mut() {
            Some((ends, most)) if (*most > 0.0) == (off > 0.0) => {
                ends[1] = share;
                if off.abs() > most.abs() {
                    *most = off;
                }
            }
            _ => stretches.push(([share, share], off)),
        }
    }
    for pair in stretches.windows(2) {
        let [([_, before], one), ([after, _], other)] = pair else {
            continue;
        };
        if one.abs() < DEPTH || other.abs() < DEPTH {
            continue;
        }
        // The point on both: a jump of the closest point from one part of the wall to another
        // changes sides too, but nowhere stands on the wall.
        let (mut a, mut b) = (*before, *after);
        for _ in 0..HALVINGS {
            let middle = 0.5 * (a + b);
            let Some(s) = stand_at(middle)? else {
                break;
            };
            if s.off.abs() <= near {
                return Ok(true);
            }
            if (s.off > 0.0) == (*one > 0.0) {
                a = middle;
            } else {
                b = middle;
            }
        }
    }
    Ok(false)
}

/// Where `p` stands against `surface` over `domain`: `None` where its closest point lies on the
/// wall's rim, or cannot be found.
fn stand(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    p: Point3,
    guess: Option<Point2>,
    near: f64,
) -> Result<Option<Stand>> {
    let opts = DropPointOptions {
        guess_uv: guess,
        ..DropPointOptions::default()
    };
    let uv = match surface.drop_point::<NoObject>(k, p, domain, &opts) {
        Ok(drop) if drop.success => drop.result_uv,
        Err(e) if e.is_cancelled() => return Err(e),
        _ => return Ok(None),
    };
    let at = |uv: Point2| surface.evaluate_point(k, uv);
    let (lo, hi) = (domain.min(), domain.max());
    let rim = [
        Point2::new(uv.x, lo.y),
        Point2::new(uv.x, hi.y),
        Point2::new(lo.x, uv.y),
        Point2::new(hi.x, uv.y),
    ];
    let (Ok(foot), Ok(normal)) = (
        at(uv),
        surface.evaluate_normal(k, uv, Side::Left, Side::Left),
    ) else {
        return Ok(None);
    };
    for q in rim {
        if !at(q).is_ok_and(|q| (q - foot).length() > 4.0 * near) {
            return Ok(None);
        }
    }
    let Some((_, normal)) = normal.length_and_unit() else {
        return Ok(None);
    };
    let off = (p - foot).dot(normal);
    // (a closest point inside the wall is square below the point)
    let aside = (p - foot - normal * off).length();
    Ok((aside <= near.max(1e-3 * off.abs())).then_some(Stand { off, uv }))
}
