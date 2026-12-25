//! A ball patch extended as itself ([`Surface::extended_sides`] on a [`BallPatch`]): its
//! own net continued Natural, still on its sphere.
//!
//! Not upstream: upstream extends a ball patch's net as any B-spline's (the base class),
//! which leaves the sphere. Here (owner, 2026-11-04) the patch's OWN net is continued
//! Natural past each side (the homogeneous polynomial of its end span carried on), so the
//! source's net and knots stay bit for bit (a face keeps its UV trims on it: the shell's
//! extended offset replaces the face's surface with UV trim creation off) and every point
//! stays on the sphere: the identity `|H - C w|^2 = R^2 w^2` that puts the net on the
//! sphere is a polynomial identity, so it holds on its continuation. The result is
//! certified on the sphere on its net ([`lies_on`]), within its rounding, and is the ball
//! patch on the same sphere.
//!
//! The patch is the sphere's triangle with one side collapsed to its pole `P` (proved: the
//! side's certified diameter's lower bound is 0), the two sides through the pole great
//! circles (meridians about the axis `C -> P`) and the third side a great circle's arc
//! across from the pole. The pole's side is collapsed (left). Each other side asked is
//! extended `distance` across it, capped (said so, [`SideExtension::UpToLimit`]):
//! - **round the pole** (a side through the pole), no farther than the sphere's radius
//!   times a quarter of the turn the patch leaves open round its axis (the shell's rule,
//!   WR-532 / WR-728: its gaps close on the rounds' ends there), and never past half that
//!   turn in longitude, so the two sides never meet;
//! - **away from the pole** (the third side), no farther than half the arc left from the
//!   third side's farthest point to the antipodal pole, where the meridians meet again
//!   (WR-728).
//!
//! A zone of the sphere between two circles through the same two points has both of its sides
//! at them collapsed, and is extended by [`zone_extended_sides`] instead.
//!
//! **The distance** across a side is measured at the side's middle on the iso across it,
//! in closed form: that iso lies on the sphere and (certified on its homogeneous control
//! points: every 4 x 4 determinant of three of them and a fourth zero within its rounding)
//! in a plane, so it is a circle, and its length from the side to the end is the circle's
//! radius times the angle swept (away from the pole the isos are meridians: the sphere's
//! radius times the angle along the great circle). The angle is the one from the side's
//! point through the extension's middle point to its end: the arc the iso runs. The Ball's
//! patch is the inverse stereographic image of a rational quadratic arc's sector (blend
//! corner `ball_triangle_patch`), so its isos run their circles monotonically, and Natural
//! carries on the same rational map. The extension parameter is solved for the distance
//! (or the cap) by bisection on that closed form, met to `1e-12` of it.
//!
//! **Weights.** An extension whose weights are not all positive is refused
//! ([`ExtendRefusal::WeightVanishes`]) naming the longest distance found whose weights are.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::sides::{ExtendedSides, SideExtension};
use super::zone::zone_extended_sides;
use super::{below_resolution, keeps, Continuity, ExtendRefusal, Local};
use crate::error::surface::SurfaceFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::{gamma, NOW};
use crate::nurbs::srf_basic::Direction;
use crate::nurbs::srf_tool::p1::extract_iso_crv;
use crate::surface::ball_patch::BallPatch;
use crate::surface::implicit::{lies_on, Implicit};
use crate::surface::side::{Across, BoxSide, Bracket};
use crate::surface::surface::Surface;
use std::f64::consts::PI;

const OP: &str = "surface::extend::ball::ball_extended_sides";

/// Doublings of the extension parameter that bracket the distance.
const BRACKET_TRIES: usize = 60;
/// Halvings of the bracket: the length met to `MEET` of it, or the bracket a few ulps wide.
const BISECTIONS: usize = 200;
/// The relative accuracy the closed-form length is met to, before the rounding of the
/// points' coordinates ([`solved_length_met`]).
const MEET: f64 = 1e-12;

/// The angle between `a` and `b`, in radians.
fn angle(a: Vec3, b: Vec3) -> f64 {
    det::atan2(a.cross(b).length(), a.dot(b))
}

/// The largest angle (radians) from the pole direction `p` to a point of the great-circle
/// arc from `a` to `b` (the short way round, normal `m = a x b`): the larger of its ends'
/// angles, and the angle of the circle's farthest point from `p` where that point lies on
/// the arc.
///
/// The farthest point is the direction of `foot = m (m . p) - p (m . m)` (minus the part of
/// `p` in the arc's plane), at the angle `pi - atan2(|p . m|, |p x m|)` from `p` (pi less
/// the angle between `p` and the plane). The angle is taken in that closed form, not as
/// `angle(p, foot)`: where `p` is (nearly) normal to the plane, every point of the circle
/// is (nearly) a quarter turn from it, `foot` is the difference of two (nearly) equal terms
/// and its direction is rounding, so `angle(p, foot)` lands anywhere in `[0, pi]` (pi at the
/// corner of a rounded box centred on a coordinate plane), while the closed form gives the
/// quarter turn its arguments say. Whether the point is on the arc is still decided on
/// `foot`; where its direction is rounding, every point of the circle is within that same
/// rounding of a quarter turn from `p`, so either answer gives the same angle to it. A
/// `foot` of exactly zero (`p` normal to the plane) is on the arc: the quarter turn.
fn farthest_from_pole(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let m = a.cross(b);
    let mut theta = angle(p, a).max(angle(p, b));
    let foot = m * m.dot(p) - p * m.dot(m);
    if a.cross(foot).dot(m) >= 0.0 && foot.cross(b).dot(m) >= 0.0 {
        theta = theta.max(PI - det::atan2(m.dot(p).abs(), p.cross(m).length()));
    }
    theta
}

fn refused(refusal: ExtendRefusal, distance: Option<f64>) -> SolidError {
    SolidError::ExtendRefused {
        operation: OP,
        refusal,
        distance,
    }
}

/// How far a side may go: round the pole by a length across it (the sphere's radius times
/// a quarter of the open turn) and no more than an angle of longitude (half the open
/// turn: the two sides never meet), or away from it by an arc along the meridians
/// (radians).
#[derive(Debug, Clone, Copy)]
enum Cap {
    Round { length: f64, turn: f64 },
    Arc(f64),
}

/// `patch` (the surface `s`) extended past the sides `asked` of its natural box by
/// `distance` as itself (module docs); `None` for a patch with no collapsed side (neither the
/// sphere's triangle nor a zone of it: extended as its net is).
pub(super) fn ball_extended_sides(
    k: &Kernel,
    s: &Surface,
    patch: &BallPatch,
    asked: &[BoxSide],
    distance: f64,
) -> Result<Option<ExtendedSides>> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the distance is not finite and positive",
        ));
    }
    // the caller's patch: `BallPatch::create` reads its net's control net, but the public
    // `net_mut` can replace the net with one that has no NURB
    if patch.net().gw_nurb().is_none() {
        return Err(Failure::new(OP, SurfaceFailure::NoNurb)
            .with_status(SM_ERR)
            .into_error());
    }
    // the net's knot box: the extension is past the net's ends, whatever box the patch keeps
    let dom = knot_box(patch.net())?;
    let mut pole_side = None;
    for side in BoxSide::ALL {
        if s.side_diameter(k, &dom, side)?.lower <= 0.0 {
            pole_side = Some(side);
            break;
        }
    }
    let Some(pole_side) = pole_side else {
        return Ok(None);
    };
    let away = match pole_side {
        BoxSide::UMin => BoxSide::UMax,
        BoxSide::UMax => BoxSide::UMin,
        BoxSide::VMin => BoxSide::VMax,
        BoxSide::VMax => BoxSide::VMin,
    };
    let net = patch.net();
    let (c, r) = (patch.centre(), patch.radius());
    if s.side_diameter(k, &dom, away)?.lower <= 0.0 {
        return zone_extended_sides(patch, [pole_side, away], asked, distance).map(Some);
    }
    let p = net.evaluate_point(pole_side.point(&dom, 0.5))? - c;
    let a = net.evaluate_point(away.point(&dom, 0.0))? - c;
    let b = net.evaluate_point(away.point(&dom, 1.0))? - c;
    let z = p * (1.0 / p.length());
    let (ax, bx) = (a - z * a.dot(z), b - z * b.dot(z));
    if !(ax.length() > 0.0 && bx.length() > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the third side's end is at the pole or its antipode",
        ));
    }
    // the turn round the pole the patch spans, and the third side's farthest point from it
    let lambda = angle(ax, bx);
    let theta = farthest_from_pole(p, a, b);
    if !(lambda > 0.0 && lambda < PI && theta > 0.0 && theta < PI) {
        return Err(SolidError::invalid_input(
            OP,
            "the patch is not a triangle under a half turn of its sphere",
        ));
    }
    let mut cur = net.copy();
    let mut sides = [SideExtension::NotAsked; 4];
    let mut extension = 0.0_f64;
    for (&side, done) in BoxSide::ALL.iter().zip(sides.iter_mut()) {
        if !asked.contains(&side) {
            continue;
        }
        if side == pole_side {
            *done = SideExtension::Collapsed;
            continue;
        }
        let cap = if side == away {
            Cap::Arc(0.5 * (PI - theta))
        } else {
            Cap::Round {
                length: r * 0.25 * (2.0 * PI - lambda),
                turn: 0.5 * (2.0 * PI - lambda),
            }
        };
        let Some((grown, across, capped, bound)) = extend_side(&cur, side, c, r, z, cap, distance)?
        else {
            *done = SideExtension::Unchanged;
            continue;
        };
        cur = grown;
        extension = extension.max(bound);
        *done = if capped {
            SideExtension::UpToLimit(across)
        } else {
            SideExtension::Extended(across)
        };
    }
    // every point on the sphere, certified on the net
    let on = Implicit::Sphere {
        centre: c,
        radius: r,
    };
    if !lies_on(&cur, &on)? {
        return Err(refused(ExtendRefusal::NotExact, None));
    }
    Ok(Some(ExtendedSides {
        surface: Surface::from(BallPatch::create(&cur, c, r)?),
        sides,
        source: 0.0,
        extension,
    }))
}

/// The box of `s`'s knots (its B-spline form's ends).
pub(super) fn knot_box(s: &BSplineSurface) -> Result<Extent2d> {
    let net = s.gw_nurb().ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the knot box was asked of a net with no NURB, though every caller passes a ball patch's net (whose NURB the entry checked), an analytic's form `AnalyticSupport::check` proved on its NURB, or an extension built from a NURB",
            },
        )
    })?;
    let (u, v) = (net.u_knots(), net.v_knots());
    match (u.first(), u.last(), v.first(), v.last()) {
        (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) => Ok(Extent2d::from_bounds(u0, v0, u1, v1)),
        _ => Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the net's NURB has an empty knot vector, though a NURB's knot vectors hold degree + 1 knots at each end",
            },
        )),
    }
}

/// The source's iso across `side` at `middle` (a point of the side): its point at the
/// opposite side and its point halfway, which with the side's own point orient the iso's
/// circle. The extension's own points cannot: at the least step they lie within about
/// `EFF_ZERO_PARAM` of each other, so their chords are nearly parallel and the sense of
/// their turn is rounding (a sense flipped by it measures the arc the long way round).
pub(super) fn source_iso(
    cur: &BSplineSurface,
    dom: &Extent2d,
    side: BoxSide,
    middle: Point2,
) -> Result<(Vec3, Vec3)> {
    let (lo, hi) = (dom.min(), dom.max());
    let (far, half) = match side {
        BoxSide::UMin | BoxSide::UMax => {
            let far = if side == BoxSide::UMin { hi.x } else { lo.x };
            (
                Point2::new(far, middle.y),
                Point2::new(0.5 * (lo.x + hi.x), middle.y),
            )
        }
        BoxSide::VMin | BoxSide::VMax => {
            let far = if side == BoxSide::VMin { hi.y } else { lo.y };
            (
                Point2::new(middle.x, far),
                Point2::new(middle.x, 0.5 * (lo.y + hi.y)),
            )
        }
    };
    Ok((cur.evaluate_point(far)?, cur.evaluate_point(half)?))
}

/// What one ask's extension measures: its length across the side and its turn round the
/// pole's axis.
#[derive(Debug, Clone, Copy)]
struct Measure {
    length: f64,
    rounding: f64,
    turn: f64,
}

/// `cur` continued Natural past `side` by `distance` across it, capped by `cap`: the
/// result, its across length, whether the cap stopped it, and its construction bound;
/// `None` where the length asked (the distance, or the length cap below it) is below the
/// side's resolution ([`below_resolution`]).
///
/// The world-frame continuation is tried first and kept where it certifies, so a result
/// that worked before does not move. Only where its position-sized bound or rounding
/// cannot certify the ask is the local-frame continuation used.
fn extend_side(
    cur: &BSplineSurface,
    side: BoxSide,
    c: Vec3,
    r: f64,
    z: Vec3,
    cap: Cap,
    distance: f64,
) -> Result<Option<(BSplineSurface, Across, bool, f64)>> {
    match extend_side_world(cur, side, c, r, z, cap, distance) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::NotExact,
            ..
        }) => extend_side_local(cur, side, c, r, z, cap, distance),
        other => other,
    }
}

/// The world-frame continuation: the source's own net in world coordinates. Its rounding is
/// sized on the part's position, so a far ask that cannot be certified falls to
/// [`extend_side_local`].
fn extend_side_world(
    cur: &BSplineSurface,
    side: BoxSide,
    c: Vec3,
    r: f64,
    z: Vec3,
    cap: Cap,
    distance: f64,
) -> Result<Option<(BSplineSurface, Across, bool, f64)>> {
    let net = cur.gw_nurb().ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the net continued past the side has no NURB, though it is the ball patch's net (whose NURB the entry checked) or an extension built from a NURB",
            },
        )
    })?;
    let source = Local::of(net, side)?;
    let dom = knot_box(cur)?;
    let middle = side.point(&dom, 0.5);
    let made = |e: f64| -> Result<Built> {
        let Some(g) = source.extended(Continuity::Natural, e)? else {
            return Ok(Built::WeightVanishes);
        };
        if !g.is_finite() {
            return Ok(Built::NotExact);
        }
        let bound = g.bound();
        let out = g.surface(side)?;
        if !keeps(net, &out, side)? {
            return Err(SolidError::port_invariant(
                OP,
                "the extension moved the source's net",
            ));
        }
        let Some(made) = super::extension_surface(net, &out) else {
            return Ok(Built::NotExact);
        };
        Ok(Built::Surface(made, bound))
    };
    // the iso across the side at its middle, from the side (0) to the extension's end (1)
    let from_end = side.at(&dom);
    let at = |s: &BSplineSurface, f: f64| -> Point2 {
        let end = knot_box(s).map_or(from_end, |d| side.at(&d));
        let from = side.at(&dom);
        let x = from + f * (end - from);
        if side.is_u() {
            Point2::new(x, middle.y)
        } else {
            Point2::new(middle.x, x)
        }
    };
    // the iso's circle, its plane through the source's own points (`source_iso`), its
    // normal turning from the source's far end through the side, outward
    let (x_far, x_half) = source_iso(cur, &dom, side, middle)?;
    let x_side = cur.evaluate_point(middle)?;
    let n = {
        let n = (x_half - x_far).cross(x_side - x_half);
        let len = n.length();
        if len.is_nan() || len <= 0.0 {
            return Err(SolidError::surface(OP, SurfaceFailure::IsoCircleUndefined));
        }
        n * (1.0 / len)
    };
    let measure = |s: &BSplineSurface| -> Result<Measure> {
        let x0 = s.evaluate_point(at(s, 0.0))? - c;
        let x1 = s.evaluate_point(at(s, 1.0))? - c;
        let cc = n * n.dot(x0);
        let (u0, u1) = (x0 - cc, x1 - cc);
        let mut phi = det::atan2(u0.cross(u1).dot(n), u0.dot(u1));
        if phi < 0.0 {
            phi += 2.0 * PI;
        }
        let (t0, t1) = (x0 - z * x0.dot(z), x1 - z * x1.dot(z));
        Ok(Measure {
            length: u0.length() * phi,
            rounding: 0.0,
            turn: angle(t0, t1),
        })
    };
    let value = |e: f64, turn: bool| -> Result<Probe> {
        Ok(match made(e)? {
            Built::Surface(s, _) => {
                let m = measure(&s)?;
                Probe::Value(if turn { m.turn } else { m.length })
            }
            Built::WeightVanishes => Probe::WeightVanishes,
            Built::NotExact => Probe::NotExact,
        })
    };
    // the length across an extension whose construction bound is `bound`, with the closed
    // form's rounding (the evaluations at the points' size, the cross products, the atan2)
    // and the points' construction bound through the angle
    let size = c.length() + r;
    let across_of = |s: &BSplineSurface, bound: f64| -> Result<Across> {
        let length = measure(s)?.length;
        let rounding = gamma(64) * (length + size) + 4.0 * bound;
        Ok(Across {
            enclosure: Bracket {
                lower: (length - rounding).max(0.0),
                upper: length + rounding,
            },
            truncation: 0.0,
            rounding,
            converged: true,
            // a closed form at the points' size: its rounding part is sized on the part
            resolution: 0.0,
        })
    };
    let range = source.range()?;
    let least = source.least_step()?;
    let asked = match cap {
        Cap::Arc(arc) => distance.min(r * arc),
        Cap::Round { length, .. } => distance.min(length),
    };
    if let Built::Surface(g, bound) = made(least)? {
        if below_resolution(Some(&across_of(&g, bound)?), bound, asked) {
            return Ok(None);
        }
    }
    // the extension parameter, the length it was solved to (the distance or its cap; none
    // where the turn's cap sets it) and whether the cap holds it short of the distance
    let (e, goal, capped) = match cap {
        Cap::Arc(arc) => {
            let target = distance.min(r * arc);
            (
                reach(&|e| value(e, false), target, range, least)?,
                Some(target),
                target < distance,
            )
        }
        Cap::Round { length, turn } => {
            // within the length cap and the turn's (none where the turn never gets there)
            let at_turn = match solve(&|e| value(e, true), turn, range, least)? {
                Reach::At(e_turn) => {
                    let Probe::Value(l_turn) = value(e_turn, false)? else {
                        return Err(SolidError::surface(
                            OP,
                            SurfaceFailure::Defect {
                                why: "the extension at the turn the solve reached could not be made, though the solve returns only an ask it made and measured, and making an ask is deterministic",
                            },
                        ));
                    };
                    Some((e_turn, l_turn))
                }
                Reach::Short(_) => None,
            };
            let target = distance.min(length);
            match at_turn {
                Some((e_turn, l_turn)) if l_turn <= target => (e_turn, None, true),
                _ => (
                    reach(&|e| value(e, false), target, range, least)?,
                    Some(target),
                    target < distance,
                ),
            }
        }
    };
    let Built::Surface(grown, bound) = made(e)? else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the extension at the distance the solve reached could not be made, though the solve returns only an ask it made and measured, and making an ask is deterministic",
            },
        ));
    };
    let across = across_of(&grown, bound)?;
    // a length solved for is met, or the extension is refused naming a length that works
    if goal.is_some_and(|goal| !solved_length_met(&across, bound, goal, size, e <= least)) {
        return Err(refused(
            ExtendRefusal::NotExact,
            super::workable(Some(&across), bound),
        ));
    }
    certify_circle(&grown, side, middle, c, size)?;
    Ok(Some((grown, across, capped, bound)))
}

fn extend_side_local(
    cur: &BSplineSurface,
    side: BoxSide,
    c: Vec3,
    r: f64,
    z: Vec3,
    cap: Cap,
    distance: f64,
) -> Result<Option<(BSplineSurface, Across, bool, f64)>> {
    let net = cur.gw_nurb().ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the net continued past the side has no NURB, though it is the ball patch's net (whose NURB the entry checked) or an extension built from a NURB",
            },
        )
    })?;
    let source = Local::of(net, side)?;
    let dom = knot_box(cur)?;
    let middle = side.point(&dom, 0.5);
    let made = |e: f64| -> Result<Option<super::local_iso::Made>> {
        let Some(g) = super::local_iso::natural(&source, side, c, e)? else {
            return Ok(None);
        };
        if !keeps(net, g.world.gw_nurb().ok_or_else(super::op_err)?, side)? {
            return Err(SolidError::port_invariant(
                OP,
                "the extension moved the source's net",
            ));
        }
        Ok(Some(g))
    };
    // the iso across the side at its middle, from the side (0) to the extension's end (1)
    let from_end = side.at(&dom);
    let at = |s: &BSplineSurface, f: f64| -> Point2 {
        let end = knot_box(s).map_or(from_end, |d| side.at(&d));
        let from = side.at(&dom);
        let x = from + f * (end - from);
        if side.is_u() {
            Point2::new(x, middle.y)
        } else {
            Point2::new(middle.x, x)
        }
    };
    // Work about the sphere centre when finding the source iso's plane, too: its
    // normal must not inherit absolute-coordinate evaluation errors.
    let (lo, hi) = (dom.min(), dom.max());
    let far_uv = if side.is_u() {
        Point2::new(if side.is_high() { lo.x } else { hi.x }, middle.y)
    } else {
        Point2::new(middle.x, if side.is_high() { lo.y } else { hi.y })
    };
    let half_uv = Point2::new(0.5 * (lo.x + hi.x), 0.5 * (lo.y + hi.y));
    let (x_far, ef) = super::measure::point(cur, far_uv, c)?;
    let (x_half, eh) = super::measure::point(cur, half_uv, c)?;
    let (x_side, es) = super::measure::point(cur, middle, c)?;
    let (a, b) = (x_half - x_far, x_side - x_half);
    let raw = a.cross(b);
    let norm = raw.length();
    // Higham §§3.1–3.4: `gamma_16` covers the two differences, six cross-product
    // products and three differences, squares/sums/sqrt, and bound arithmetic.
    let ea = ef + eh + gamma(2) * (x_half.length() + x_far.length());
    let eb = es + eh + gamma(2) * (x_side.length() + x_half.length());
    let en = (a.length() * eb + b.length() * ea + ea * eb + gamma(16) * a.length() * b.length())
        * (1.0 + gamma(8));
    if norm.partial_cmp(&en) != Some(std::cmp::Ordering::Greater) {
        return Err(refused(ExtendRefusal::NotExact, None));
    }
    let n = raw * (1.0 / norm);
    let nerr = (2.0 * en / (norm - en) + gamma(8)) * (1.0 + gamma(8));
    let measure = |g: &super::local_iso::Made| -> Result<Measure> {
        let s = &g.local;
        let (x0, e0) = super::measure::point(s, at(s, 0.0), Vec3::ZERO)?;
        let (x1, e1) = super::measure::point(s, at(s, 1.0), Vec3::ZERO)?;
        let cc = n * n.dot(x0);
        let (u0, u1) = (x0 - cc, x1 - cc);
        let radius = u0.length();
        // The projection's sensitivity to its normal and point, plus its dot,
        // product, difference and norm's `gamma_16` (Higham §§3.1–3.4).
        let er = (2.0 * e0
            + (2.0 * nerr + nerr * nerr) * x0.length()
            + gamma(16) * (x0.length() + radius))
            * (1.0 + gamma(8));
        let (chord, chord_err) = super::measure::chord(s, at(s, 0.0), at(s, 1.0))?;
        let bound = g.bound;
        let eu = (er + e0 + e1 + 4.0 * bound) * (1.0 + gamma(8));
        let sense = super::measure::turn_sign(u0, u1, n, eu, nerr);
        // Endpoint perturbations move the chord and projected radius. Retain
        // 4*bound conservatively, propagating it through asin rather than adding
        // a fixed length error near a diameter.
        let (length, rounding) = super::measure::oriented_arc(
            (chord, chord_err + 4.0 * bound),
            (radius, er + 4.0 * bound),
            sense,
        )?;
        let (t0, t1) = (x0 - z * x0.dot(z), x1 - z * x1.dot(z));
        Ok(Measure {
            length,
            rounding,
            turn: angle(t0, t1),
        })
    };
    // The probes that steer the solve for an extension parameter are plain evaluations in
    // the local frame: they may be asked far past what is certified, and nothing is accepted
    // from them. The extension finally built is measured by `measure`, and where the two
    // lengths differ by more than the stop the parameter is settled on `measure`'s ([`settle`]).
    let probe = |s: &BSplineSurface| -> Result<Measure> {
        let x0 = s.evaluate_point(at(s, 0.0))?;
        let x1 = s.evaluate_point(at(s, 1.0))?;
        let cc = n * n.dot(x0);
        let (u0, u1) = (x0 - cc, x1 - cc);
        let mut phi = det::atan2(u0.cross(u1).dot(n), u0.dot(u1));
        if phi < 0.0 {
            phi += 2.0 * PI;
        }
        let (t0, t1) = (x0 - z * x0.dot(z), x1 - z * x1.dot(z));
        Ok(Measure {
            length: u0.length() * phi,
            rounding: 0.0,
            turn: angle(t0, t1),
        })
    };
    let value = |e: f64, turn: bool| -> Result<Probe> {
        Ok(match made(e)? {
            Some(g) => {
                let m = probe(&g.local)?;
                Probe::Value(if turn { m.turn } else { m.length })
            }
            None => Probe::WeightVanishes,
        })
    };
    let across_of = |g: &super::local_iso::Made| -> Result<Across> {
        let m = measure(g)?;
        Ok(super::measure::across((m.length, m.rounding)))
    };
    let range = source.range()?;
    let least = source.least_step()?;
    let asked = match cap {
        Cap::Arc(arc) => distance.min(r * arc),
        Cap::Round { length, .. } => distance.min(length),
    };
    if let Some(g) = made(least)? {
        if below_resolution(Some(&across_of(&g)?), g.bound, asked) {
            return Ok(None);
        }
    }
    // the extension parameter, the length it was solved to (the distance or its cap; none
    // where the turn's cap sets it) and whether the cap holds it short of the distance
    let (e, goal, capped) = match cap {
        Cap::Arc(arc) => {
            let target = distance.min(r * arc);
            (
                reach(&|e| value(e, false), target, range, least)?,
                Some(target),
                target < distance,
            )
        }
        Cap::Round { length, turn } => {
            // within the length cap and the turn's (none where the turn never gets there)
            let at_turn = match solve(&|e| value(e, true), turn, range, least)? {
                Reach::At(e_turn) => {
                    let Probe::Value(l_turn) = value(e_turn, false)? else {
                        return Err(SolidError::surface(
                            OP,
                            SurfaceFailure::Defect {
                                why: "the extension at the turn the solve reached could not be made, though the solve returns only an ask it made and measured, and making an ask is deterministic",
                            },
                        ));
                    };
                    Some((e_turn, l_turn))
                }
                Reach::Short(_) => None,
            };
            let target = distance.min(length);
            match at_turn {
                Some((e_turn, l_turn)) if l_turn <= target => (e_turn, None, true),
                _ => (
                    reach(&|e| value(e, false), target, range, least)?,
                    Some(target),
                    target < distance,
                ),
            }
        }
    };
    let extension = |e: f64| -> Result<(super::local_iso::Made, Across)> {
        let g = made(e)?.ok_or_else(|| {
            SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the extension at the distance the solve reached could not be made, though the solve returns only an ask it made and measured, and making an ask is deterministic",
                },
            )
        })?;
        let across = across_of(&g)?;
        Ok((g, across))
    };
    let (mut e, (mut g, mut across)) = (e, extension(e)?);
    // the points' size, as in the world frame: the centre's distance from the origin and
    // the radius
    let size = c.length() + r;
    // The probe turns the side's own radius through the angle between the iso's ends; the
    // acceptance measures the chord between them. Where the stored points are off the sphere
    // by their rounding (`d` at the extension's end) the two differ by `d tan(angle / 2)`,
    // which far from the origin is past the stop (solidcraft#32235): the parameter is then
    // settled on the length that is accepted. An ask the probe's length already meets is kept.
    if let Some(goal) = goal {
        if !solved_length_met(&across, g.bound, goal, size, e <= least) {
            let measured = |e: f64| -> Result<Probe> {
                let Some(g) = made(e)? else {
                    return Ok(Probe::WeightVanishes);
                };
                match measure(&g) {
                    Ok(m) => Ok(Probe::Value(m.length)),
                    Err(SolidError::ExtendRefused { .. }) => Ok(Probe::NotExact),
                    Err(other) => Err(other),
                }
            };
            if let Some(settled) = settle(&measured, goal, e, least)? {
                e = settled;
                (g, across) = extension(e)?;
            }
        }
    }
    let bound = g.bound;
    let grown = g.world;
    // a length solved for is met, or the extension is refused naming a length that works
    if goal.is_some_and(|goal| !solved_length_met(&across, bound, goal, size, e <= least)) {
        return Err(refused(
            ExtendRefusal::NotExact,
            super::workable(Some(&across), bound),
        ));
    }
    // The certificate is sized on the ball and its extension, not the centre's position.
    certify_circle_local(&grown, side, middle, c)?;
    Ok(Some((grown, across, capped, bound)))
}

/// Whether the across length `across` of an extension whose construction bound is `bound`
/// meets the length `goal` it was solved to: the measure exact at it (converged, its rounding
/// within the owner's `1e-6` of it) and its middle within the bisection's stop of it, at or
/// past it at the least step (`least_step`), which can be no shorter. A bisection that ran
/// out before meeting it does not.
///
/// The stop is `MEET` of the goal plus one rounding of the points' coordinates, `size` being
/// their largest (the centre's distance from the origin and the radius). Far from the origin
/// the solved length and the one measured differ by a few `1e-12` whatever the goal, a
/// rounding of coordinates near `1e5`, which `MEET` of a short goal does not cover
/// (solidcraft#32235). At the origin the added term is a rounding of the ball's own size, well
/// under `MEET` of any goal the solve is asked.
pub(super) fn solved_length_met(
    across: &Across,
    bound: f64,
    goal: f64,
    size: f64,
    least_step: bool,
) -> bool {
    let off = across.enclosure.mid() - goal;
    let stop = MEET * goal + f64::EPSILON * size;
    super::exact(across, bound, goal)
        && if least_step {
            off >= -stop
        } else {
            off.abs() <= stop
        }
}

/// What making one extension ask yielded (`extend_side_world`, `analytic::extend_side`).
pub(super) enum Built {
    /// Built surface and its construction bound.
    Surface(BSplineSurface, f64),
    /// A weight was not positive (or turned past a half turn).
    WeightVanishes,
    /// Overflowed or would merge source knots during knot fixup.
    NotExact,
}

/// What one extension ask yielded ([`solve`]).
#[derive(Debug, Clone, Copy)]
pub(super) enum Probe {
    /// Made and measured to this value.
    Value(f64),
    /// A weight was not positive (or turned past a half turn): refuses with
    /// [`ExtendRefusal::WeightVanishes`].
    WeightVanishes,
    /// Overflowed or would merge source knots during knot fixup: refuses with
    /// [`ExtendRefusal::NotExact`].
    NotExact,
}

/// Where `f` reaches its target ([`solve`]).
pub(super) enum Reach {
    /// At this extension parameter.
    At(f64),
    /// Never: `f` stops growing (its curve's continuation tends to a point, or a longer ask
    /// would overflow or merge source knots) short of the target, at this value.
    Short(f64),
}

/// The extension parameter where `f` (increasing from 0) reaches `target`: bracketed by
/// doubling from `e0`, then bisected. A target past every positive ask is refused naming the
/// longest value found. No ask is below `least`, the shortest extension the side's knot can
/// carry ([`Local::least_step`]): a target its value is proved past is below the side's
/// resolution and asked of no solve ([`below_resolution`], the callers' check); a shorter
/// target is met by it.
///
/// [`Local::least_step`]: super::Local::least_step
pub(super) fn solve(
    f: &dyn Fn(f64) -> Result<Probe>,
    target: f64,
    e0: f64,
    least: f64,
) -> Result<Reach> {
    let (mut lo, mut lo_v) = (0.0_f64, 0.0_f64);
    let mut hi = None;
    let mut bad: Option<(f64, bool)> = None;
    let mut e = e0.max(least);
    for _ in 0..BRACKET_TRIES {
        match f(e)? {
            Probe::Value(v) if v >= target => {
                hi = Some(e);
                break;
            }
            // no longer growing: the continuation tends to its limit point
            Probe::Value(v) if lo > 0.0 && v - lo_v <= MEET * v => return Ok(Reach::Short(v)),
            Probe::Value(v) => {
                lo = e;
                lo_v = v;
                e *= 2.0;
            }
            Probe::WeightVanishes => {
                bad = Some((e, true));
                break;
            }
            Probe::NotExact => {
                bad = Some((e, false));
                break;
            }
        }
    }
    let hi = match (hi, bad) {
        (Some(h), _) => h,
        (None, Some((mut b, mut weight_vanishes))) => {
            // the longest valid ask below the first that could not be made
            for _ in 0..BISECTIONS {
                let m = (0.5 * (lo + b)).max(least);
                if !(m > lo && m < b) {
                    break;
                }
                match f(m)? {
                    Probe::Value(v) if v >= target => {
                        return Ok(Reach::At(bisect(f, target, lo, m, least)?))
                    }
                    Probe::Value(v) => {
                        lo = m;
                        lo_v = v;
                    }
                    Probe::WeightVanishes => {
                        b = m;
                        weight_vanishes = true;
                    }
                    Probe::NotExact => {
                        b = m;
                        weight_vanishes = false;
                    }
                }
            }
            if weight_vanishes {
                return Err(refused(
                    ExtendRefusal::WeightVanishes,
                    (lo_v > 0.0).then_some(lo_v),
                ));
            }
            return Ok(Reach::Short(lo_v));
        }
        (None, None) => return Ok(Reach::Short(lo_v)),
    };
    Ok(Reach::At(bisect(f, target, lo, hi, least)?))
}

/// The parameter where `f` reaches `target` (no ask below `least`, [`solve`]), or refused
/// as not exact naming the longest value reached.
pub(super) fn reach(
    f: &dyn Fn(f64) -> Result<Probe>,
    target: f64,
    e0: f64,
    least: f64,
) -> Result<f64> {
    match solve(f, target, e0, least)? {
        Reach::At(e) => Ok(e),
        Reach::Short(v) => Err(refused(ExtendRefusal::NotExact, (v > 0.0).then_some(v))),
    }
}

/// Bisection of `[lo, hi]` (`f(lo) < target <= f(hi)`) until `f` is within `MEET` of the
/// target, asking nothing below `least` (`least` itself when the target is below its value).
fn bisect(
    f: &dyn Fn(f64) -> Result<Probe>,
    target: f64,
    lo: f64,
    hi: f64,
    least: f64,
) -> Result<f64> {
    let (mut lo, mut hi) = (lo, hi);
    for _ in 0..BISECTIONS {
        let m = (0.5 * (lo + hi)).max(least);
        if !(m > lo && m < hi) {
            break;
        }
        let Probe::Value(v) = f(m)? else {
            return Err(SolidError::surface(
                OP,
                SurfaceFailure::ExtensionNotMadeInBracket,
            ));
        };
        if (v - target).abs() <= MEET * target {
            return Ok(m);
        }
        if v < target {
            lo = m;
        } else {
            hi = m;
        }
    }
    Ok(hi)
}

/// The parameter near `e` where `f` (increasing) is within `MEET` of `target`, for an `e`
/// solved on another measure of the same length: bracketed from `e` by the share of the target
/// `f` misses it by, doubled until it is on the other side, then bisected ([`bisect`]). `None`
/// where the bracket meets an ask that cannot be made or measured, or `least` with `f` still
/// past the target: `e` stays the answer there.
pub(super) fn settle(
    f: &dyn Fn(f64) -> Result<Probe>,
    target: f64,
    e: f64,
    least: f64,
) -> Result<Option<f64>> {
    let Probe::Value(v) = f(e)? else {
        return Ok(None);
    };
    let short = v < target;
    let mut step = 2.0 * e * ((v - target).abs() / target).max(f64::EPSILON);
    for _ in 0..BRACKET_TRIES {
        let m = if short {
            e + step
        } else {
            (e - step).max(least)
        };
        let Probe::Value(w) = f(m)? else {
            return Ok(None);
        };
        if short && w >= target {
            return within_bracket(bisect(f, target, e, m, least));
        }
        if !short && w < target {
            return within_bracket(bisect(f, target, m, e, least));
        }
        if !short && m <= least {
            return Ok(None);
        }
        step *= 2.0;
    }
    Ok(None)
}

/// [`settle`]'s answer from its [`bisect`]: an ask inside the bracket that cannot be made or
/// measured leaves `e` the answer (`None`), as a bracket end that cannot does, so the length is
/// refused naming one that works rather than failing; any other error is passed on.
fn within_bracket(found: Result<f64>) -> Result<Option<f64>> {
    match found {
        Ok(e) => Ok(Some(e)),
        Err(e)
            if matches!(
                e.surface_failure(),
                Some(SurfaceFailure::ExtensionNotMadeInBracket)
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Whether the iso across `side` of `s` at the side's middle `middle` lies in a plane:
/// every determinant of three spread homogeneous control points (from the centre `c`) and
/// a fourth is zero within its rounding (`size` the points' absolute size), and the three
/// span a plane. Refused as not exact otherwise.
fn certify_circle(
    s: &BSplineSurface,
    side: BoxSide,
    middle: Point2,
    c: Vec3,
    size: f64,
) -> Result<()> {
    let net = s.gw_nurb().ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the extension certified on its circle has no NURB, though the extension built it from a NURB",
            },
        )
    })?;
    // the iso along the side's across direction: a u-curve across a u side
    let (t, dir) = if side.is_u() {
        (middle.y, Direction::U)
    } else {
        (middle.x, Direction::V)
    };
    let iso = extract_iso_crv(net, t, dir)?;
    let mut rows: Vec<[f64; 4]> = Vec::new();
    let mut mags: Vec<f64> = Vec::new();
    for p in iso.cpts() {
        let w = if p.w == NOW { 1.0 } else { p.w };
        rows.push([p.x - c.x * w, p.y - c.y * w, p.z - c.z * w, w]);
        mags.push(p.x.abs().max(p.y.abs()).max(p.z.abs()) + (size + 1.0) * w.abs());
    }
    let n = rows.len();
    let (Some(&r0), Some(&rm), Some(&rl)) = (rows.first(), rows.get(n / 2), rows.last()) else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the iso across the side has no control points, though an extracted iso has degree + 1 or more",
            },
        ));
    };
    let (Some(&m0), Some(&mm), Some(&ml)) = (mags.first(), mags.get(n / 2), mags.last()) else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the iso's magnitudes are fewer than its rows, though one is pushed with each row",
            },
        ));
    };
    let g = |row: [f64; 4], x: usize| row.get(x).copied().unwrap_or(0.0);
    // the 3 x 3 minor of the three spread rows on columns i, j, l
    let minor = |i: usize, j: usize, l: usize| -> f64 {
        g(r0, i) * (g(rm, j) * g(rl, l) - g(rm, l) * g(rl, j))
            - g(r0, j) * (g(rm, i) * g(rl, l) - g(rm, l) * g(rl, i))
            + g(r0, l) * (g(rm, i) * g(rl, j) - g(rm, j) * g(rl, i))
    };
    let three = m0 * mm * ml;
    // the three span a plane: a minor well past its rounding
    let spans = [(0, 1, 2), (0, 1, 3), (0, 2, 3), (1, 2, 3)]
        .iter()
        .any(|&(i, j, l)| minor(i, j, l).abs() > 1e3 * 6.0 * gamma(16) * three);
    if !spans {
        return Err(refused(ExtendRefusal::NotExact, None));
    }
    let (m123, m023, m013, m012) = (
        minor(1, 2, 3),
        minor(0, 2, 3),
        minor(0, 1, 3),
        minor(0, 1, 2),
    );
    for (&row, &mag) in rows.iter().zip(&mags) {
        // expansion along the fourth row; |fl(det) - det| <= gamma_K per(|A|) <= gamma_K 4!
        // times the product of the rows' sizes
        let det = -g(row, 0) * m123 + g(row, 1) * m023 - g(row, 2) * m013 + g(row, 3) * m012;
        if det.abs() > gamma(32) * 24.0 * three * mag {
            return Err(refused(ExtendRefusal::NotExact, None));
        }
    }
    Ok(())
}

/// The local-frame certificate: the net is moved into the ball's own frame (centre `c` at
/// the origin) before the iso is extracted, so the extraction's rounding, like the
/// determinant's, is sized on the ball and its extension and not on the centre's distance
/// from the origin. Far out, a budget sized on the world coordinates covered the plane's own
/// minor and a perfectly spread plane was refused as not exact (solidcraft#32235). The stored
/// points' own rounding stays sized on where they are stored, once.
fn certify_circle_local(s: &BSplineSurface, side: BoxSide, middle: Point2, c: Vec3) -> Result<()> {
    let net = s.gw_nurb().ok_or_else(|| {
        SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the extension certified on its circle has no NURB, though the extension built it from a NURB",
            },
        )
    })?;
    // the iso along the side's across direction: a u-curve across a u side
    let (t, dir) = if side.is_u() {
        (middle.y, Direction::U)
    } else {
        (middle.x, Direction::V)
    };
    // The net in the ball's frame: each homogeneous point `(w x, w y, w z, w)` moved to
    // `(w (x - c), w)`, each coordinate one fused rounding of its exact local value, so its
    // error is a rounding of the local coordinate and never of `c w` at the centre's size.
    let mut local_net = net.clone();
    let (mut input, mut stored) = (0.0_f64, 0.0_f64);
    for (i, row) in net.cpts().iter().enumerate() {
        for (j, p) in row.iter().enumerate() {
            let w = if p.w == NOW { 1.0 } else { p.w };
            stored = stored.max(p.x.abs().max(p.y.abs()).max(p.z.abs()));
            let q = local_net.cpt_mut(i, j)?;
            q.x = (-c.x).mul_add(w, p.x);
            q.y = (-c.y).mul_add(w, p.y);
            q.z = (-c.z).mul_add(w, p.z);
            input = input.max(q.x.abs().max(q.y.abs()).max(q.z.abs()) + w.abs());
        }
    }
    let iso = extract_iso_crv(&local_net, t, dir)?;
    let degree = if side.is_u() { net.q() } else { net.p() };
    // Convex de Boor extraction: <=12q+4 operations on a path; the extra five cover the
    // translation's rounding (relative to the local coordinate) and evaluating this bound
    // (Higham §3). Every input is local, so that budget is the ball's size, not the world's.
    // The stored points themselves are known only to their rounding where they are stored, as
    // `lies_on` reads a net (`|H| + |O| W`): far out a few ulps of the world coordinates, which
    // no frame they are read in makes smaller. That is the one place the world's size enters.
    let error = (gamma(12 * degree + 9) * input + gamma(4) * stored) * (1.0 + gamma(8));
    let mut rows: Vec<[f64; 4]> = Vec::new();
    let mut mags: Vec<f64> = Vec::new();
    for p in iso.cpts() {
        let w = if p.w == NOW { 1.0 } else { p.w };
        let local = [p.x, p.y, p.z, w];
        mags.push(local.iter().fold(0.0_f64, |m, x| m.max(x.abs())));
        rows.push(local);
    }
    let n = rows.len();
    let (Some(&r0), Some(&rm), Some(&rl)) = (rows.first(), rows.get(n / 2), rows.last()) else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the iso across the side has no control points, though an extracted iso has degree + 1 or more",
            },
        ));
    };
    let (Some(&m0), Some(&mm), Some(&ml)) = (mags.first(), mags.get(n / 2), mags.last()) else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the iso's magnitudes are fewer than its rows, though one is pushed with each row",
            },
        ));
    };
    let g = |row: [f64; 4], x: usize| row.get(x).copied().unwrap_or(0.0);
    // the 3 x 3 minor of the three spread rows on columns i, j, l
    let minor = |i: usize, j: usize, l: usize| -> f64 {
        g(r0, i) * (g(rm, j) * g(rl, l) - g(rm, l) * g(rl, j))
            - g(r0, j) * (g(rm, i) * g(rl, l) - g(rm, l) * g(rl, i))
            + g(r0, l) * (g(rm, i) * g(rl, j) - g(rm, j) * g(rl, i))
    };
    let three = m0 * mm * ml;
    // Product perturbation without subtracting nearly equal products. These
    // three terms contain all seven nonempty subsets of perturbed factors.
    let perturb =
        ((m0 + error) * (mm + error) * error + (m0 + error) * error * ml + error * mm * ml)
            * (1.0 + gamma(12));
    // the three span a plane: a minor well past arithmetic AND input rounding
    let spans = [(0, 1, 2), (0, 1, 3), (0, 2, 3), (1, 2, 3)]
        .iter()
        .any(|&(i, j, l)| minor(i, j, l).abs() > 1e3 * 6.0 * (gamma(16) * three + perturb));
    if !spans {
        return Err(refused(ExtendRefusal::NotExact, None));
    }
    let (m123, m023, m013, m012) = (
        minor(1, 2, 3),
        minor(0, 2, 3),
        minor(0, 1, 3),
        minor(0, 1, 2),
    );
    for (&row, &mag) in rows.iter().zip(&mags) {
        // expansion along the fourth row; |fl(det) - det| <= gamma_K per(|A|) <= gamma_K 4!
        // times the product of the rows' sizes
        let det = -g(row, 0) * m123 + g(row, 1) * m023 - g(row, 2) * m013 + g(row, 3) * m012;
        let tolerance = 24.0
            * (gamma(32) * three * mag + perturb * (mag + error) + three * error)
            * (1.0 + gamma(12));
        if det.abs() > tolerance {
            return Err(refused(ExtendRefusal::NotExact, None));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #15108: the corner patch of a rounded box centred on `y = 0`, its pole one ulp-ish off
    /// the normal of its third side's plane. Every point of that side is a quarter turn from
    /// the pole; `angle(p, foot)` on the rounded `foot` gave pi and the patch was refused.
    #[test]
    fn a_pole_normal_to_the_third_side_is_a_quarter_turn_from_it() {
        let a = Vec3::new(0.0, 0.0, 3.0);
        let b = Vec3::new(-3.0, 0.0, 0.0);
        for p in [
            Vec3::new(0.0, 3.000_000_000_000_001_8, 0.0),
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::new(1e-15, 3.0, -2e-15),
        ] {
            let theta = farthest_from_pole(p, a, b);
            assert!((theta - 0.5 * PI).abs() <= 1e-14, "{p:?}: {theta}");
        }
    }

    /// A pole tilted a resolved amount off the normal: the closed form, pi/2 plus the tilt
    /// (the farthest point on the arc lies away from the tilt).
    #[test]
    fn a_tilted_pole_is_the_tilt_past_a_quarter_turn() {
        let a = Vec3::new(0.0, 0.0, 3.0);
        let b = Vec3::new(-3.0, 0.0, 0.0);
        for t in [1e-9_f64, 1e-6, 1e-3, 0.3] {
            // tilted towards (1, 0, -1): the farthest point is (-1, 0, 1) / sqrt 2, inside the arc
            let p = Vec3::new(
                det::sin(t) / 2f64.sqrt(),
                det::cos(t),
                -det::sin(t) / 2f64.sqrt(),
            ) * 3.0;
            let theta = farthest_from_pole(p, a, b);
            assert!((theta - (0.5 * PI + t)).abs() <= 1e-14, "{t}: {theta}");
        }
    }

    /// Real defects are still caught: a pole on the third side's great circle, across from a
    /// point of the side, is a half turn from it (the patch is refused: not under a half
    /// turn), and a pole whose farthest point is off the arc takes the arc's end.
    #[test]
    fn a_pole_on_the_third_sides_circle_is_still_a_half_turn() {
        let a = Vec3::new(1.0, 0.0, 0.0);
        let b = Vec3::new(0.0, 1.0, 0.0);
        let p = Vec3::new(-1.0, -1.0, 0.0);
        let theta = farthest_from_pole(p, a, b);
        assert!(theta >= PI, "{theta}");
        // its farthest point (1, -1, 0) / sqrt 2 is off the arc: the end a, 3/4 of a half turn
        let q = Vec3::new(-1.0, 1.0, 0.0);
        let theta = farthest_from_pole(q, a, b);
        assert!((theta - 0.75 * PI).abs() <= 1e-15, "{theta}");
    }

    /// The circle certificate in the ball's frame (solidcraft#32235) still refuses an iso off
    /// its plane. A half circle of radius 10 round `c` (two rational quarter arcs along u, their
    /// middle points of weight 1/sqrt 2), lofted along v from `z = c.z` to `c.z + 2`, so its
    /// u-iso at `v = 0.5` lies in the plane `z = c.z + 1`: certified at the origin and far out.
    /// Then the first arc's middle point on the `v = 0` row is raised by `d`, so the iso's sits
    /// `d / 2` off the plane: refused. By hand, the iso's ends and middle (10, 0, 1, 1),
    /// (0, 10, 1, 1), (-10, 0, 1, 1) in the ball's frame give the minors m012 = 200 and
    /// m013 = 200 (m023 = m123 = 0), so the raised point's determinant is -100 d w. The
    /// budget it is held to is under 6e-9 at the origin and under 1e-5 far out (the stored
    /// points' rounding, near 2e5 there), so d = 1e-8 at the origin and 1e-4 at both are past it
    /// a hundred times or more.
    #[test]
    fn an_iso_off_its_plane_is_still_refused_in_the_balls_frame() {
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as Net;
        let half = |c: Vec3, d: f64| -> BSplineSurface {
            let h = std::f64::consts::FRAC_1_SQRT_2;
            let arc = [
                (10.0, 0.0, 1.0),
                (10.0, 10.0, h),
                (0.0, 10.0, 1.0),
                (-10.0, 10.0, h),
                (-10.0, 0.0, 1.0),
            ];
            let rows: Vec<Vec<CPoint>> = arc
                .iter()
                .enumerate()
                .map(|(i, &(x, y, w))| {
                    [0.0, 2.0]
                        .iter()
                        .enumerate()
                        .map(|(j, &z)| {
                            let z = if i == 1 && j == 0 { z + d } else { z };
                            CPoint::new((c.x + x) * w, (c.y + y) * w, (c.z + z) * w, w)
                        })
                        .collect()
                })
                .collect();
            let u = vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
            let net = Net::new(rows, 2, 1, u, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
            BSplineSurface::from_gw_nurb(&net)
        };
        let middle = Point2::new(0.5, 0.5);
        let far = Vec3::new(100_000.0, -200_000.0, 50_000.0);
        for (c, raised) in [(Vec3::ZERO, &[1e-8, 1e-4][..]), (far, &[1e-4][..])] {
            let flat = certify_circle_local(&half(c, 0.0), BoxSide::UMin, middle, c);
            assert!(flat.is_ok(), "{c:?}: {flat:?}");
            for &d in raised {
                let off = certify_circle_local(&half(c, d), BoxSide::UMin, middle, c);
                assert!(off.is_err(), "{c:?}, raised {d}: certified");
            }
        }
    }
}
