//! A bounded surface continued straight past the sides of its box where what it cuts lies
//! beyond them: the tool a split takes from a face whose surface ends inside what it cuts
//! (#32917; Split Body's #15508).
//!
//! **The model.** A face tool is its surface over its own box, continued past exactly those
//! sides of the box where a cut by it would end inside the target, until each such side has
//! left the target's box. An unbounded surface (a plane, a cylinder's or a cone's height) runs
//! on by itself; a bounded one (a B-spline's knot box) does not, so its cut stops at its edge.
//!
//! - **Which sides:** those whose iso-curve meets what is cut off its rim, asked of the B-rep
//!   ([`crate::query::tool_reach::sides_meeting`]), and those that end on the rim where the cut parts
//!   nothing ([`crate::query::tool_reach::sides_to_continue`]): this module is the surface half, given
//!   the sides.
//! - **How** ([`continued_across`]): each such side by the kernel's one extension, Ruled
//!   ([`Surface::extended_sides`] with [`Continuity::Ruled`]): every row runs on straight along
//!   its end tangent, tangent continuous across the side, exact at any distance (one span by
//!   degree elevation of a line). Over the source's box the result is the source: its net and
//!   knots kept bit for bit, or, for a rational net whose end weights differ in ratio, within
//!   the bound the extension proves ([`Continued::source`], at most a quarter of the
//!   tolerance). It is the rule the other tools already keep: a plane, a cylinder or cone
//!   along its axis, and an open sketch curve's end tangent all run on straight.
//! - **How far:** from a 64th of `R`, the diagonal of the box holding the region and the
//!   surface, doubling until the continuation's far side is proved outside the box holding both the
//!   region and the source: the control points of a thin piece along it, cut along the side
//!   until each piece's box misses that box (an axis plane apart from it). Every ruling starts
//!   inside that box, and a box is convex, so past its far end a ruling never comes back:
//!   every distance past the exit makes the same cut, and the doubling cannot change it. A distance
//!   whose rounding passes the tolerance (`R 2^n ε > tol`) is past what a straight ruling can
//!   mean at the part's size: the doubling stops there ([`doublings`], with the tolerance
//!   left to the strip's evaluation, a quarter of it over its degree).
//! - **Refused, with the reason** ([`NotContinued`]), never a crack and never a silent miss: a
//!   side that closes to a point or turns round an axis; the extension's own refusals; a
//!   continuation that folds before it leaves the region (its normal proved nonzero on every
//!   piece of the strip whose box meets the region, `certify_regular` at distance 0, else the
//!   fold found on a ruling); one whose far side never leaves (a ruling with no direction); a
//!   rational net whose product form rounds the source past a quarter of the tolerance.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion: the pieces are
//! cut on work lists bounded by [`MAX_DEPTH`].

use crate::blend::fillet_section::station::{as_b_spline, Nurbs};
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::nurbs_enclosure::nurbs_partials_over_box;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::offset::construction::sheets::{certify_regular, Regularity};
use crate::surface::extend::SideExtension;
use crate::surface::extend::{Continuity, ExtendRefusal};
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;

/// How many times a piece is cut in two, at most, to prove it apart from the region or
/// regular: `2^MAX_DEPTH` pieces along a side.
pub const MAX_DEPTH: usize = 8;

/// Rulings a fold is looked for on, across a piece not proved regular.
const FOLD_RULINGS: usize = 9;

/// How many halvings of `R` the continuation's distance starts at ([`continued_across`]).
const START_HALVINGS: usize = 6;

/// `2^START_HALVINGS`.
const START_DIVISOR: f64 = 64.0;

/// Steps along a ruling a fold is bracketed in, before it is halved down.
const FOLD_STEPS: usize = 64;

/// Halvings of a fold's bracket: to the rounding of the distance.
const FOLD_HALVINGS: usize = 60;

/// How short the normal is, against its length at the side, where a ruling's normal turns
/// against the side's for that to be a fold ([`fold_on_rulings`]): along a straight ruling the
/// normal is `a + λ b` (`a` the side's), so it turns past a right angle only once, and either
/// vanishes there (a fold: `b` against `a`, its bracket halved down to rounding, far below this)
/// or is `tan θ` of `a`'s length there (`θ` between `a` and `−b`): a regular twist.
const FOLD_VANISHES: f64 = 1e-6;

/// Why a side of a surface is not continued ([`continued_across`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NotContinued {
    /// The side closes to a point there: a pole or an apex.
    ClosesToPoint,
    /// The surface turns round an axis there.
    RoundAxis,
    /// Continued straight on, it folds back on itself this far past the side, before it
    /// leaves the region: its normal vanishes there, on a ruling.
    Folds(f64),
    /// Continued straight on, it is proved free of folds only this far past the side, short
    /// of leaving the region, though no fold was found: every piece of the strip nearer the side
    /// is proved regular or outside the region, and the nearest piece not proved begins here.
    NotProvedRegular(f64),
    /// Its continuation keeps positive weights only up to this distance, where one is named.
    WeightVanishes(Option<f64>),
    /// Its continuation can't be made exactly past this distance, where one is named.
    NotExact(Option<f64>),
    /// Its far side never leaves the region: the surface has no direction across the side at
    /// some point. The distance is the last one tried.
    NoDirection(f64),
    /// The surface has no NURBS form to continue (an offset, a curve-bounded surface).
    NoNet,
    /// The face is held by its definition (a round, a sweep, a ball patch), its net a certified
    /// approximation of it over the net's own box only: the net continued would stand a bare
    /// B-spline in for the definition past the box. [`continued_across`], which sees only a
    /// net, never finds this: a caller that knows the face gives it. A face that keeps its offset
    /// is not one of these: it counts as its net, and that is continued.
    HeldByDefinition,
}

/// A surface continued past some sides of its box ([`continued_across`]).
#[derive(Debug, Clone)]
pub struct Continued {
    /// The whole continued surface: over the source's own box the source, within
    /// [`Continued::source`] of it (bit for bit where that is 0), and the continuation past the
    /// sides.
    pub surface: Surface,
    /// The pieces of [`Continued::surface`] outside the source's box: a strip past each side
    /// continued and a corner where two meet, each its own surface over its own box.
    pub pieces: Vec<Surface>,
    /// How far each side of the source's box was continued, in [`BoxSide::ALL`]'s order
    /// (`None`: not continued).
    pub reach: [Option<f64>; 4],
    /// How far the result over the source's box is from the source
    /// ([`crate::surface::extend::ExtendedSides::source`]): 0 where the source's net is kept bit
    /// for bit; a rational net whose end weights differ in ratio may move by a proved bound, at
    /// most a quarter of the tolerance ([`continued_across`] refuses past it).
    pub source: f64,
}

/// How many times a reach of `reach` doubles before its rounding passes `tol`: the least `n`
/// with `reach 2^n ε > tol` (at least 1, at most 64). Past it a straight ruling's far end is
/// known only to more than the part's tolerance, so a far side not yet out of the region
/// never will be.
#[must_use]
pub fn doublings(reach: f64, tol: f64) -> usize {
    let ratio = tol / (reach * f64::EPSILON);
    if !(ratio.is_finite() && ratio > 1.0) {
        return 1;
    }
    let mut n = 1usize;
    let mut at = 2.0_f64;
    while at <= ratio && n < 64 {
        at *= 2.0;
        n += 1;
    }
    n
}

/// The iso-curve of `s` along side `side` of its box `dom`, exactly (a B-spline's own row).
///
/// # Errors
///
/// Those of [`Surface::create_iso_parametric_curve`].
pub fn side_curve(k: &Kernel, s: &Surface, dom: &Extent2d, side: BoxSide) -> Result<Curve> {
    let param = if side.is_u() {
        SurfParamType::U
    } else {
        SurfParamType::V
    };
    Ok(
        s.create_iso_parametric_curve(k, param, side.at(dom), 0.0, Some(dom), false)?
            .curve,
    )
}

/// The fewest parts each knot span of a curve is cut into by [`curves_on_sides`].
const SPAN_PARTS: u32 = 9;

/// Whether every curve of `curves` (over its interval) stays on the sides `sides` of `s`'s box
/// `dom`: sampled along every knot span, each sample within `on` of one of the sides'
/// iso-curves (by the iso-curve's own gap more, where it is approximated). A span has more
/// samples than its curve has degrees, so one that meets a straight side at all of them runs
/// along it, and cannot leave it and come back in between. With the box's
/// sides covered by the edges of a face, this says the face has no edge inside the box: no
/// notch or slit, however narrow.
///
/// # Errors
///
/// Those of the iso-curves, the knots, the evaluations and the point drops.
pub fn curves_on_sides(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    sides: &[BoxSide],
    curves: &[(&Curve, Extent1d)],
    on: f64,
) -> Result<bool> {
    let mut isos = Vec::new();
    for &side in sides {
        let param = if side.is_u() {
            SurfParamType::U
        } else {
            SurfParamType::V
        };
        let iso = s.create_iso_parametric_curve(k, param, side.at(dom), 0.0, Some(dom), false)?;
        isos.push((iso.curve, on + iso.max_gap_3d));
    }
    for &(curve, interval) in curves {
        let (lo, hi) = (interval.min(), interval.max());
        let (knots, _) = curve.knots(k, Some(&interval))?;
        let parts = u32::try_from(curve.degree()?)
            .unwrap_or(SPAN_PARTS)
            .max(SPAN_PARTS);
        let mut from = lo;
        for to in knots.into_iter().filter(|&t| t > lo && t < hi).chain([hi]) {
            for i in 0..=parts {
                let t = from + (to - from) * f64::from(i) / f64::from(parts);
                // the last sample is the span's end itself, whatever the sum rounds to
                let t = if i == parts { to } else { t };
                let p = curve.evaluate_point(k, t)?;
                if !on_one(k, &isos, p)? {
                    return Ok(false);
                }
            }
            from = to;
        }
    }
    Ok(true)
}

/// Whether `p` is within its tolerance of one of the curves `isos`.
fn on_one(k: &Kernel, isos: &[(Curve, f64)], p: Vec3) -> Result<bool> {
    for (iso, tol) in isos {
        let foot = iso.drop_point(
            k,
            &iso.natural_interval(),
            p,
            None,
            *tol,
            None,
            SolverOperation::Minimize,
        )?;
        if foot.success && foot.distance <= *tol {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `s` continued straight (Ruled) past each side of `sides` until its far side there is
/// proved outside `region`, as the module docs say, or why not. `tol` is the tolerance of what
/// the continuation cuts.
///
/// # Errors
///
/// The kernel's errors from the extension (other than its refusals, which are
/// [`NotContinued`]), the boxes, the regularity proof and the splits.
pub fn continued_across(
    k: &Kernel,
    s: &Surface,
    sides: &[BoxSide],
    region: &Extent3d,
    tol: f64,
) -> Result<std::result::Result<Continued, NotContinued>> {
    let source = s.natural_uv_domain_with_nurb(k)?;
    for side in sides {
        if s.side_diameter(k, &source, *side)?.upper <= 0.0 {
            return Ok(Err(NotContinued::ClosesToPoint));
        }
    }
    let Some(net) = as_b_spline(k, s)? else {
        return Ok(Err(NotContinued::NoNet));
    };
    let Some(own) = net.piece_box(&source) else {
        return Ok(Err(NotContinued::NoNet));
    };
    let size = own.union(region).size();
    let reach = size.length().max(tol);
    let mut region = *region;
    region.expand_absolute(tol);
    // The exit is proved against the box holding the source too: every ruling starts in it, so
    // one whose far end is outside it never comes back into it (a box is convex), and every
    // distance past that makes the same cut. Outside the region alone, a ruling that starts
    // beside it could still be on its way in.
    let bound = own.union(&region);
    // Evaluating a strip whose control points are about `D` across rounds by about `p D ε`
    // (`p` its degree), so the doubling stops where that passes the quarter of the tolerance
    // the source is kept to.
    let p = net
        .degree(SurfParamType::U)
        .max(net.degree(SurfParamType::V))
        .max(1);
    let budget = 0.25 * tol / p as f64;
    // From a 64th of `R`, so the distance taken is within twice the least that leaves: every
    // distance past the exit makes the same cut, and the shortest keeps the strip's net
    // nearest the source's (a long one can make a net SMLib refuses as doubling back).
    let mut distance = reach / START_DIVISOR;
    for _ in 0..doublings(reach, budget) + START_HALVINGS {
        let e = match s.extended_sides(k, sides, Continuity::Ruled, distance) {
            Ok(e) => e,
            Err(SolidError::ExtendRefused {
                refusal,
                distance: d,
                ..
            }) => {
                return Ok(Err(match refusal {
                    ExtendRefusal::WeightVanishes => NotContinued::WeightVanishes(d),
                    ExtendRefusal::PastPole | ExtendRefusal::PastApex => {
                        NotContinued::ClosesToPoint
                    }
                    ExtendRefusal::OverATurn => NotContinued::RoundAxis,
                    _ => NotContinued::NotExact(d),
                }))
            }
            Err(e) => return Err(e),
        };
        let mut reached = [None; 4];
        for ((done, side), slot) in e.sides.iter().zip(BoxSide::ALL).zip(reached.iter_mut()) {
            if !sides.contains(&side) {
                continue;
            }
            match done {
                SideExtension::Extended(_) => *slot = Some(distance),
                SideExtension::Collapsed | SideExtension::UpToLimit(_) => {
                    return Ok(Err(NotContinued::ClosesToPoint))
                }
                SideExtension::AroundAxis => return Ok(Err(NotContinued::RoundAxis)),
                SideExtension::Unchanged => return Ok(Err(NotContinued::NotExact(None))),
                // a closed direction, or a plane's unbounded side: nothing to continue
                SideExtension::Closed | SideExtension::Unbounded | SideExtension::NotAsked => {}
            }
        }
        if e.source > 0.25 * tol || e.extension > 0.25 * tol {
            return Ok(Err(NotContinued::NotExact(None)));
        }
        let grown = e.surface;
        let dom = grown.natural_uv_domain_with_nurb(k)?;
        let Some(grown_net) = as_b_spline(k, &grown)? else {
            return Ok(Err(NotContinued::NoNet));
        };
        let mut out = true;
        for (side, slot) in BoxSide::ALL.into_iter().zip(&reached) {
            if slot.is_some() && !far_side_out(&grown_net, &source, &dom, side, &bound) {
                out = false;
                break;
            }
        }
        if !out {
            distance *= 2.0;
            continue;
        }
        for (side, slot) in BoxSide::ALL.into_iter().zip(&reached) {
            if slot.is_none() {
                continue;
            }
            if let Some(why) = strip_folds(k, &grown, &grown_net, &source, &dom, side, &region)? {
                return Ok(Err(why));
            }
        }
        let pieces = outside_pieces(k, &grown, &source, &reached)?;
        return Ok(Ok(Continued {
            surface: grown,
            pieces,
            reach: reached,
            source: e.source,
        }));
    }
    // the loop doubles after each distance it tries
    Ok(Err(NotContinued::NoDirection(0.5 * distance)))
}

/// The parameter box of the strip `dom` grew past side `side` of `source`: from the source's
/// side to the grown box's, across the grown box along the side.
fn strip(source: &Extent2d, dom: &Extent2d, side: BoxSide) -> Extent2d {
    let (u0, u1, v0, v1) = (dom.u_min(), dom.u_max(), dom.v_min(), dom.v_max());
    match side {
        BoxSide::UMin => Extent2d::from_bounds(u0, v0, source.u_min(), v1),
        BoxSide::UMax => Extent2d::from_bounds(source.u_max(), v0, u1, v1),
        BoxSide::VMin => Extent2d::from_bounds(u0, v0, u1, source.v_min()),
        BoxSide::VMax => Extent2d::from_bounds(u0, source.v_max(), u1, v1),
    }
}

/// `b` cut in two halves across its longer side in parameters (`along_u`: across u only).
fn halves(b: &Extent2d, along_u: Option<bool>) -> [Extent2d; 2] {
    let cut_u = along_u.unwrap_or_else(|| b.u_max() - b.u_min() >= b.v_max() - b.v_min());
    if cut_u {
        let m = 0.5 * (b.u_min() + b.u_max());
        [
            Extent2d::from_bounds(b.u_min(), b.v_min(), m, b.v_max()),
            Extent2d::from_bounds(m, b.v_min(), b.u_max(), b.v_max()),
        ]
    } else {
        let m = 0.5 * (b.v_min() + b.v_max());
        [
            Extent2d::from_bounds(b.u_min(), b.v_min(), b.u_max(), m),
            Extent2d::from_bounds(b.u_min(), m, b.u_max(), b.v_max()),
        ]
    }
}

/// Whether the box of the piece of `net` over `b` misses `region` (an axis plane parts them);
/// `false` where no box is certain.
fn misses(net: &BSplineSurface, b: &Extent2d, region: &Extent3d) -> bool {
    net.piece_box(b)
        .is_some_and(|bx| bx.min_distance_squared(region) > 0.0)
}

/// Whether the far side of the strip past `side` lies outside `region` (the box holding the
/// source and what it cuts, so no ruling comes back): a thin piece along it
/// (a sixteenth of the strip across), cut along the side until each part's control points'
/// box misses the region, [`MAX_DEPTH`] cuts at most.
fn far_side_out(
    net: &BSplineSurface,
    source: &Extent2d,
    dom: &Extent2d,
    side: BoxSide,
    region: &Extent3d,
) -> bool {
    let s = strip(source, dom, side);
    let (u0, u1, v0, v1) = (s.u_min(), s.u_max(), s.v_min(), s.v_max());
    let thin = match side {
        BoxSide::UMin => Extent2d::from_bounds(u0, v0, u0 + (u1 - u0) / 16.0, v1),
        BoxSide::UMax => Extent2d::from_bounds(u1 - (u1 - u0) / 16.0, v0, u1, v1),
        BoxSide::VMin => Extent2d::from_bounds(u0, v0, u1, v0 + (v1 - v0) / 16.0),
        BoxSide::VMax => Extent2d::from_bounds(u0, v1 - (v1 - v0) / 16.0, u1, v1),
    };
    // cut along the side: across the other parameter
    let along_u = Some(!side.is_u());
    let mut work = vec![(thin, 0usize)];
    while let Some((b, depth)) = work.pop() {
        if misses(net, &b, region) {
            continue;
        }
        if depth >= MAX_DEPTH {
            return false;
        }
        for h in halves(&b, along_u) {
            work.push((h, depth + 1));
        }
    }
    true
}

/// Why the strip of `grown` past `side` is refused for folding inside `region`, or `None`:
/// every piece whose box meets the region proved regular (`certify_regular` at distance 0:
/// its normal nowhere zero), cut in halves [`MAX_DEPTH`] times at most. The pieces still not
/// proved are all found before anything is said ([`unproved_span`]), so a distance said is to
/// the nearest of them, whatever order they were cut in; between the side and the farthest of
/// them the rulings are looked along for a fold ([`fold_on_rulings`]).
fn strip_folds(
    k: &Kernel,
    grown: &Surface,
    net: &BSplineSurface,
    source: &Extent2d,
    dom: &Extent2d,
    side: BoxSide,
    region: &Extent3d,
) -> Result<Option<NotContinued>> {
    let Some(nurb) = net.gw_nurb() else {
        return Ok(Some(NotContinued::NoNet));
    };
    let whole = strip(source, dom, side);
    let mut work = vec![(whole, 0usize)];
    let mut unproved = Vec::new();
    while let Some((b, depth)) = work.pop() {
        if misses(net, &b, region) {
            continue;
        }
        let r = certify_regular(
            k,
            nurb,
            0.0,
            Some([b.u_min(), b.u_max(), b.v_min(), b.v_max()]),
        )?;
        if r == Regularity::Regular {
            continue;
        }
        if depth < MAX_DEPTH {
            for h in halves(&b, None) {
                work.push((h, depth + 1));
            }
            continue;
        }
        unproved.push(b);
    }
    let Some(span) = unproved_span(&unproved, side, side.at(source)) else {
        return Ok(None);
    };
    fold_on_rulings(k, grown, net, source, &whole, span, side).map(Some)
}

/// Across the strip past `side` (the side at parameter `at`), how far the pieces `unproved`
/// reach: the parameter where the nearest of them begins and where the farthest ends (`None`
/// for none). The pieces cover the strip with the proved ones, so every point of the strip
/// nearer the side than the first is in a piece proved regular or apart from the region.
fn unproved_span(unproved: &[Extent2d], side: BoxSide, at: f64) -> Option<[f64; 2]> {
    let mut span: Option<[f64; 2]> = None;
    for b in unproved {
        let (s0, s1) = if side.is_u() {
            (b.u_min(), b.u_max())
        } else {
            (b.v_min(), b.v_max())
        };
        let (near, far) = if (s0 - at).abs() <= (s1 - at).abs() {
            (s0, s1)
        } else {
            (s1, s0)
        };
        span = Some(match span {
            None => [near, far],
            Some([n, f]) => [
                if (near - at).abs() < (n - at).abs() {
                    near
                } else {
                    n
                },
                if (far - at).abs() > (f - at).abs() {
                    far
                } else {
                    f
                },
            ],
        });
    }
    span
}

/// A fold of the strip `whole` past `side`, where pieces of it from `span[0]` to `span[1]`
/// (across the side, [`unproved_span`]) are not proved regular: on [`FOLD_RULINGS`] rulings
/// across the whole strip, each looked along from the side as far as `span[1]`, the point where
/// the normal turns against the side's normal there (bracketed in [`FOLD_STEPS`] steps, then
/// halved), where the normal has vanished there ([`FOLD_VANISHES`]), and its distance from the
/// side, the least on any of them ([`NotContinued::Folds`]); none found, the distance from the
/// side to `span[0]` on the middle ruling ([`NotContinued::NotProvedRegular`]).
///
/// A turn alone is no fold: along a straight ruling the normal is `a + λ b`, and where `b` is
/// not against `a` it turns past a right angle without ever vanishing, the strip twisting but
/// regular. On a ruling the turn is passed once at most, so one whose normal is still there
/// where it turns has no fold.
fn fold_on_rulings(
    k: &Kernel,
    grown: &Surface,
    net: &BSplineSurface,
    source: &Extent2d,
    whole: &Extent2d,
    span: [f64; 2],
    side: BoxSide,
) -> Result<NotContinued> {
    let cn = Nurbs::of(net)?;
    let at = side.at(source);
    // (along the side, across it) as (u, v)
    let uv = |t: f64, s: f64| {
        if side.is_u() {
            Point2::new(s, t)
        } else {
            Point2::new(t, s)
        }
    };
    let normal = |p: Point2| -> Option<Vec3> {
        let d = nurbs_partials_over_box(&cn, p.x, p.x, p.y, p.y, 1, 0).ok()?;
        let (su, sv) = (d.at(1, 0), d.at(0, 1));
        let su = Vec3::new(su.x.mid(), su.y.mid(), su.z.mid());
        let sv = Vec3::new(sv.x.mid(), sv.y.mid(), sv.z.mid());
        Some(su.cross(sv))
    };
    // the rulings across the whole strip along the side, so the nearest fold is among them
    let (t0, t1) = if side.is_u() {
        (whole.v_min(), whole.v_max())
    } else {
        (whole.u_min(), whole.u_max())
    };
    let [near, far] = span;
    let mut least: Option<f64> = None;
    for i in 0..FOLD_RULINGS {
        let t = t0 + (t1 - t0) * (i as f64) / ((FOLD_RULINGS - 1) as f64);
        let Some(n0) = normal(uv(t, at)) else {
            continue;
        };
        let turned = |s: f64| normal(uv(t, s)).is_some_and(|n| n.dot(n0) <= 0.0);
        let mut lo = at;
        let mut hi = None;
        for j in 1..=FOLD_STEPS {
            let s = at + (far - at) * (j as f64) / (FOLD_STEPS as f64);
            if turned(s) {
                hi = Some(s);
                break;
            }
            lo = s;
        }
        let Some(mut hi) = hi else { continue };
        for _ in 0..FOLD_HALVINGS {
            let m = 0.5 * (lo + hi);
            if turned(m) {
                hi = m;
            } else {
                lo = m;
            }
        }
        // a fold only where the normal is gone: past the turn it is a twist
        let gone = normal(uv(t, hi)).is_some_and(|n| n.length() <= FOLD_VANISHES * n0.length());
        if !gone {
            continue;
        }
        let p0 = grown.evaluate_point(k, uv(t, at))?;
        let p = grown.evaluate_point(k, uv(t, hi))?;
        let d = p.distance(p0);
        least = Some(least.map_or(d, |l: f64| l.min(d)));
    }
    if let Some(d) = least {
        return Ok(NotContinued::Folds(d));
    }
    let mid = 0.5 * (t0 + t1);
    let p0 = grown.evaluate_point(k, uv(mid, at))?;
    let p = grown.evaluate_point(k, uv(mid, near))?;
    Ok(NotContinued::NotProvedRegular(p.distance(p0)))
}

/// The pieces of `grown` outside the box `source` (the strips past the sides `reached` names
/// and the corners between two of them), each split off exactly at the source's sides.
fn outside_pieces(
    k: &Kernel,
    grown: &Surface,
    source: &Extent2d,
    reached: &[Option<f64>; 4],
) -> Result<Vec<Surface>> {
    let [u_lo, u_hi, v_lo, v_hi] = reached.map(|r| r.is_some());
    // the columns across u: (piece, whether it is the source's own column)
    let mut columns: Vec<(Surface, bool)> = Vec::new();
    let mut rest = grown.copy(k)?;
    if u_lo {
        let (low, high) = rest.split_at(k, source.u_min(), SurfParamType::U)?;
        columns.push((low, false));
        rest = high;
    }
    if u_hi {
        let (low, high) = rest.split_at(k, source.u_max(), SurfParamType::U)?;
        columns.push((low, true));
        columns.push((high, false));
    } else {
        columns.push((rest, true));
    }
    let mut out = Vec::new();
    for (column, own) in columns {
        let mut rest = column;
        let mut cells: Vec<(Surface, bool)> = Vec::new();
        if v_lo {
            let (low, high) = rest.split_at(k, source.v_min(), SurfParamType::V)?;
            cells.push((low, false));
            rest = high;
        }
        if v_hi {
            let (low, high) = rest.split_at(k, source.v_max(), SurfParamType::V)?;
            cells.push((low, true));
            cells.push((high, false));
        } else {
            cells.push((rest, true));
        }
        for (cell, own_row) in cells {
            if !(own && own_row) {
                out.push(cell);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic::Surface as Net;

    fn k() -> Kernel {
        Kernel::default()
    }

    /// A bilinear (degree 1 × 1) patch through four corners: the first pair the row u = 0 (v
    /// running from the first corner to the second), the second pair the row u = 1.
    fn bilinear(c: [[f64; 3]; 4]) -> Surface {
        let p = |q: [f64; 3]| CPoint::new(q[0], q[1], q[2], NOW);
        let rows = vec![vec![p(c[0]), p(c[1])], vec![p(c[2]), p(c[3])]];
        let n = Net::new(
            rows,
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&n))
    }

    fn region(lo: [f64; 3], hi: [f64; 3]) -> Extent3d {
        Extent3d::from_bounds(lo[0], lo[1], lo[2], hi[0], hi[1], hi[2])
    }

    #[test]
    fn the_doubling_stops_where_the_rounding_passes_the_tolerance() {
        // 100 · 2^n · ε > 1e-6 first at n = 26 (2^25 = 3.4e7 < 1e-8 / ε = 4.5e7 < 2^26)
        assert_eq!(doublings(100.0, 1e-6), 26);
        assert_eq!(doublings(1.0, 0.0), 1);
        assert_eq!(doublings(f64::NAN, 1e-6), 1);
    }

    /// A flat strip on z = 0 (x 0…100, y 0…120) continued past its y sides into a region
    /// y −10…130 stays on its plane and its own box keeps its net: the far sides leave the
    /// region, and the pieces past it are the two strips.
    #[test]
    fn a_flat_strip_runs_on_in_its_plane_past_the_region() {
        let s = bilinear([
            [0.0, 0.0, 0.0],
            [0.0, 120.0, 0.0],
            [100.0, 0.0, 0.0],
            [100.0, 120.0, 0.0],
        ]);
        let kk = k();
        let c = continued_across(
            &kk,
            &s,
            &[BoxSide::VMin, BoxSide::VMax],
            &region([20.0, -10.0, -30.0], [30.0, 130.0, 30.0]),
            1e-6,
        )
        .unwrap()
        .unwrap();
        assert_eq!(c.source, 0.0);
        assert_eq!(c.pieces.len(), 2);
        assert!(c.reach[0].is_none() && c.reach[1].is_none());
        assert!(c.reach[2].is_some() && c.reach[3].is_some());
        let dom = c.surface.natural_uv_domain_with_nurb(&kk).unwrap();
        for v in [dom.v_min(), dom.v_max()] {
            let p = c.surface.evaluate_point(&kk, Point2::new(0.5, v)).unwrap();
            assert!(p.z.abs() <= 1e-9, "{p:?}");
            assert!(p.y < -10.0 || p.y > 130.0, "{p:?}");
        }
    }

    /// A flat trapezoid on y = 0 narrowing up, (−10, 0, 0) to (10, 0, 0) below and (−5, 0, 10)
    /// to (5, 0, 10) above, continued up past z = 10 into a region reaching z = 40: its
    /// rulings meet at (0, 0, 20), where its width is gone and its normal turns over. The
    /// middle ruling gets there first, 10 past the side (the outer ones √125 = 11.18).
    #[test]
    fn a_strip_whose_rulings_meet_inside_the_region_is_refused_for_folding() {
        let s = bilinear([
            [-10.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [-5.0, 0.0, 10.0],
            [5.0, 0.0, 10.0],
        ]);
        let kk = k();
        let r = continued_across(
            &kk,
            &s,
            &[BoxSide::UMax],
            &region([-30.0, -5.0, -5.0], [30.0, 5.0, 40.0]),
            1e-6,
        )
        .unwrap();
        match r {
            Err(NotContinued::Folds(d)) => assert!((d - 10.0).abs() <= 1e-6, "{d}"),
            other => panic!("{other:?}"),
        }
    }

    /// A strip that twists is not a fold. `S(u, v) = (u, (1 − u) v, u (v − 1)²)` over u −1…1,
    /// v 0…1 (straight in u: degree 1 by 2), its strip past u = 0 (`UMax` of u −1…0) looked
    /// along for folds out to u = 1. Its normal is `(−2uv(v − 1) − (1 − u)(v − 1)², −2u(v − 1),
    /// 1 − u)`, which vanishes only at (1, 1), √2 past the side on the ruling v = 1: there it
    /// folds. On every other ruling the normal turns past a right angle without vanishing
    /// (v = ½: at u = 17/19, its length 0.99 against 1.03 at the side; v = ⅜: 0.98 past the
    /// side, which a turn alone took for the fold). On v 0…⅞ alone nothing folds, and the
    /// strip is not proved regular from u = ½ (`span[0]`): on the middle ruling v = 7/16 that is
    /// ½ |(1, −v, (1 − v)²)| past the side.
    #[test]
    fn a_strip_that_only_twists_is_not_taken_for_a_fold() {
        let p = |x: f64, y: f64, z: f64| CPoint::new(x, y, z, NOW);
        // the controls in v of y = (1 − u) v and z = u (v − 1)² at u = −1 and u = 1
        let rows = vec![
            vec![p(-1.0, 0.0, -1.0), p(-1.0, 1.0, 0.0), p(-1.0, 2.0, 0.0)],
            vec![p(1.0, 0.0, 1.0), p(1.0, 0.0, 0.0), p(1.0, 0.0, 0.0)],
        ];
        let n = Net::new(
            rows,
            1,
            2,
            vec![-1.0, -1.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let net = BSplineSurface::from_gw_nurb(&n);
        let s = Surface::from(net.clone());
        let kk = k();
        let source = Extent2d::from_bounds(-1.0, 0.0, 0.0, 1.0);
        let whole = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let on = |u: f64, v: f64| s.evaluate_point(&kk, Point2::new(u, v)).unwrap();
        assert!(on(0.5, 0.5).distance(Vec3::new(0.5, 0.25, 0.125)) <= 1e-12);
        assert!(on(-1.0, 1.0).distance(Vec3::new(-1.0, 2.0, 0.0)) <= 1e-12);
        match fold_on_rulings(&kk, &s, &net, &source, &whole, [0.5, 1.0], BoxSide::UMax).unwrap() {
            NotContinued::Folds(d) => assert!((d - 2.0_f64.sqrt()).abs() <= 1e-9, "{d}"),
            other => panic!("{other:?}"),
        }
        let twisting = Extent2d::from_bounds(0.0, 0.0, 1.0, 0.875);
        let v: f64 = 7.0 / 16.0;
        let w = 1.0 - v;
        let expected = 0.5 * (1.0 + v * v + w * w * w * w).sqrt();
        match fold_on_rulings(&kk, &s, &net, &source, &twisting, [0.5, 1.0], BoxSide::UMax).unwrap()
        {
            NotContinued::NotProvedRegular(d) => {
                assert!((d - expected).abs() <= 1e-9, "{d} vs {expected}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// A strip that narrows to a point at its side (a row of one point) is left: it closes to
    /// a point there.
    #[test]
    fn a_side_that_closes_to_a_point_is_refused() {
        let s = bilinear([
            [-10.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 0.0, 10.0],
            [0.0, 0.0, 10.0],
        ]);
        let kk = k();
        let r = continued_across(
            &kk,
            &s,
            &[BoxSide::UMax],
            &region([-30.0, -5.0, -5.0], [30.0, 5.0, 40.0]),
            1e-6,
        )
        .unwrap();
        assert_eq!(r.map(|c| c.reach), Err(NotContinued::ClosesToPoint));
    }

    /// The pieces not proved regular are told from the side by how near they begin, whatever
    /// order they were found in: past u = 1 (`UMax`) the nearest begins at 1.1 and the farthest
    /// ends at 2; before u = 0 (`UMin`) at −0.4 and −2.
    #[test]
    fn the_unproved_span_is_from_the_nearest_piece_to_the_farthest() {
        let piece = |u0: f64, u1: f64| Extent2d::from_bounds(u0, 0.0, u1, 1.0);
        assert_eq!(
            unproved_span(&[piece(1.5, 2.0), piece(1.1, 1.2)], BoxSide::UMax, 1.0),
            Some([1.1, 2.0])
        );
        assert_eq!(
            unproved_span(&[piece(-0.5, -0.4), piece(-2.0, -1.5)], BoxSide::UMin, 0.0),
            Some([-0.4, -2.0])
        );
        assert_eq!(unproved_span(&[], BoxSide::UMax, 1.0), None);
    }

    /// A rational net whose end weights differ in ratio (1 and 2 on its two columns) continued
    /// past u = 1 a short way, into a region up to y = 1.5: over the source's box the result is
    /// the source within the bound it says, and that bound is within a quarter of the
    /// tolerance.
    ///
    /// Why 1.5: the rulings leave (1, 1, v) along (0.5, 1, v(v − 1)/(1 + v)), all in the plane
    /// y − 1 = 2(x − 1). With a = y − 1 past the side, the ruling from v is
    /// z = v + a v(v − 1)/(1 + v), and neighbouring rulings meet where
    /// a = (1 + v)²/(1 − 2v − v²) (for v < √2 − 1 only), least at v = 0: a = 1, the point
    /// (1.5, 2, 0), √1.25 along the ruling. A region up to y = 2 has that fold on its corner and
    /// is refused for it, rightly. Up to y = 1.5 (a ≤ 0.5) the normal's length is at least
    /// (1 + v)(1 − a), half its length at the side, so the strip is regular wherever it meets
    /// the region.
    #[test]
    fn over_its_own_box_a_continued_rational_net_is_within_the_bound_it_says() {
        let p = |x: f64, y: f64, z: f64, w: f64| CPoint::new(x, y, z, w);
        let rows = vec![
            vec![p(0.0, 0.0, 0.0, 1.0), p(0.0, 0.0, 1.0, 1.0)],
            vec![p(0.5, 0.0, 0.0, 1.0), p(1.0, 0.0, 2.0, 2.0)],
            vec![p(1.0, 1.0, 0.0, 1.0), p(1.0, 1.0, 1.0, 1.0)],
        ];
        let n = Net::new(
            rows,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let s = Surface::from(BSplineSurface::from_gw_nurb(&n));
        let kk = k();
        let tol = 1e-6;
        match continued_across(
            &kk,
            &s,
            &[BoxSide::UMax],
            &region([0.0, 0.0, 0.0], [1.5, 2.0, 1.0]),
            tol,
        )
        .unwrap()
        {
            Err(NotContinued::Folds(d)) => assert!((d - 1.25_f64.sqrt()).abs() <= 1e-6, "{d}"),
            other => panic!("{other:?}"),
        }
        let c = continued_across(
            &kk,
            &s,
            &[BoxSide::UMax],
            &region([0.0, 0.0, 0.0], [1.5, 1.5, 1.0]),
            tol,
        )
        .unwrap()
        .unwrap();
        assert!(c.source <= 0.25 * tol, "{}", c.source);
        assert!(c.reach[1].is_some());
        for u in [0.0, 0.25, 0.5, 0.75, 1.0] {
            for v in [0.0, 0.3, 0.5, 0.9, 1.0] {
                let uv = Point2::new(u, v);
                let was = s.evaluate_point(&kk, uv).unwrap();
                let now = c.surface.evaluate_point(&kk, uv).unwrap();
                assert!(was.distance(now) <= c.source, "{u} {v}: {was:?} {now:?}");
            }
        }
    }
}
