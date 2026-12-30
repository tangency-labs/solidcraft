//! Whether a curve is proved to lie within a distance of two surfaces: the check
//! `MateEdges` makes before it keeps an offset edge whose ends match the mated intersection
//! (not upstream).
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                     | Upstream |
//! |--------------------------|----------|
//! | [`curve_on_surfaces`]    | none     |
//!
//! **The bound.** For a curve `C` and a surface `S`, split the curve's parameter range into
//! segments `[a, b]`, each inside one polynomial piece of `C`. At both ends take any surface
//! point `S(w_a)`, `S(w_b)` (the surface's closest point; any point gives an upper bound) and
//! join them in the surface's parameters by the straight line `w(t)`. The distance of `C(t)`
//! from `S` is at most `|g(t)|`, `g = C - S(w)`, and linear interpolation of `g` misses it
//! by at most `h^2 / 8 sup |g''|` (`h = b - a`): so the distance is at most
//! `max(|g(a)|, |g(b)|) + h^2 / 8 sup |g''|` on the segment. With `w' = (du, dv) / h`
//! constant, `g'' = C'' - (S_uu du^2 + 2 S_uv du dv + S_vv dv^2) / h^2`. `C(a)`, `C(b)`,
//! `C''` and the surface's point and second partials are enclosed in rounded interval
//! arithmetic ([`curve_derivs_over`], [`partials_over`]) over the segment and the parameter
//! box of `w`. A segment over the distance is cut in two, to [`MAX_DEPTH`] halvings.
//!
//! **Early reject.** On a net whose second partials are constant (a non-rational bilinear
//! net, as flat B-spline faces are), `g'' h^2 = C'' h^2 - 2 S_uv du dv` exactly, so a lower
//! bound of `|C''|` over a segment (from the curve's enclosure over it, or over a segment it
//! was halved from) bounds `h^2 / 8 |g''|` from below. Where that lower bound already puts a
//! segment over the distance, the enclosure above would too, and the segment is halved
//! without it ([`bend_low`]): the halvings and the result are those of the check without
//! the early reject.
//!
//! **Hulls.** `C''` and the net's second partials are enclosed apart, so where they cancel the
//! bound above sees it only to the width of the two boxes, and where the curve bends inside a
//! flat face not at all: the more segments, the larger the part. So on a net (not an
//! offset of one) the difference itself is bounded first (module `hull`): a curve on a flat
//! face by its control points' distances from the face, a segment along any other net by the
//! Bernstein coefficients of `C - S(w)`. What that does not prove goes on as before, with every
//! segment it had.
//!
//! **Offsets.** For an offset `O = S + d n` of a B-spline net (`n = N / |N|`,
//! `N = S_u x S_v`), `S` is replaced by `O`: its point by the net's point plus `d N / |N|`
//! (enclosed by interval division, `|N|` proved at least twice `EFF_ZERO`, where the offset
//! takes that normal), and its second derivative along
//! `w` by the net's plus `d n''`, bounded by `|n''| <= 2 |N''| / |N| + 5 |N'|^2 / |N|^2`
//! (from `n'' = N''/r - 2 N' r'/r^2 + N (2 r'^2 / r^3 - r''/r^2)`, `r = |N|`, `|r'| <= |N'|`,
//! `|r''| <= (|N'|^2 + r |N''|) / r`), `N'` and `N''` along `w` from the net's partials to
//! the third order. An offset is checked only over its net's own domain, where it is that
//! formula (outside it the offset may evaluate an extension).
//!
//! The interpolation bound needs `g` once continuously differentiable: the segments are cut
//! at the curve's knots, and where the line `w` crosses a crease line of the surface (an
//! interior knot of multiplicity at least its degree, for an offset one less: there the
//! parameterisation is not continuously differentiable, as at the quarter arcs of a
//! rational cylinder), at a point on that line exactly, so each piece lies in one closed
//! patch; a piece that still crosses one is not proved there.
//!
//! **Seams.** Of a foot's parameters (a point on a seam or pole has several) the one nearest
//! the segment's other foot is taken. Where the two feet still lie more than half the
//! domain apart in a coordinate (the curve runs across a closed net's seam), the segment is
//! cut where the line between them, the short way round, leaves the domain: the first piece
//! ends on that domain edge, the second starts on the opposite one, each bounded on its own
//! (its end points need only be surface points; a net not closed there leaves a gap that is
//! not proved).
//!
//! **Feet.** A segment's end point is solved for by a local closest-point solve from the
//! foot already found at the nearest curve parameter; the global solve is used where there
//! is none, the local one does not converge or its point lies farther than the distance.
//! Any surface point gives an upper bound, so a seeded foot keeps the proof sound; where the
//! check with seeded feet proves nothing, it is run again with every foot solved globally
//! (its result then is the one without seeding).
//!
//! **Planes and cones.** A plane or a cone (a cylinder is one) is bounded in closed form by
//! its distance function instead (module `analytic`): a line by its segment, an ellipse by
//! the rational NURB it evaluates through, a B-spline as above.
//!
//! The curve is taken as the kernel evaluates it: a B-spline, an ellipse's NURB, a line's
//! analytic segment (`Line::segment_over`, rounding included); a NURBS curve only over its
//! own domain `[u_p, u_n]` (past it a polynomial piece's continuation is not the curve).
//!
//! Deviations: none (no upstream counterpart). Checked: a B-spline or ellipse on B-spline
//! nets or offsets of them, and a line, ellipse or B-spline on planes and cones; anything
//! else (spheres, tori, surfaces of revolution, blends, offsets of analytic surfaces) is
//! not proved (`false`). Recursion: none (explicit stacks, at most [`MAX_DEPTH`] halvings of
//! each knot span and [`MAX_SEGMENTS`] segments in all for one check, past which nothing is
//! proved).

use crate::blend::fillet_section::certificate::{curve_derivs_over, NurbsCurve};
use crate::blend::fillet_section::interval::{round_down, round_up, Ivl};
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::Nurbs;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignored, Result};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::mass::enclosure::partials_over;
use crate::math::Point3;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::CPoint;
use crate::query::api_queries::surface_closest_point;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;

mod analytic;
mod hull;

use analytic::{on_analytic, Analytic, Local, Path};

const OP: &str = "offset::curve_on_surfaces";

/// The most halvings of one knot span of the curve.
pub const MAX_DEPTH: u32 = 24;

/// The most segments one check examines, over all the curve's knot spans and both
/// surfaces; past it the curve is not proved.
pub const MAX_SEGMENTS: usize = 1 << 16;

/// Whether a net normal `N` of length at least `r` is the one an offset takes there:
/// `OffsetSurface::point_with` uses `N / |N|` only where `|N|^2` is at least `EFF_ZERO^2`
/// and another normal below, so the bound holds only above it (twice `EFF_ZERO`, a margin
/// for the rounding of its `|N|^2`).
fn normal_as_offset(r: f64) -> bool {
    r >= 2.0 * crate::math::EFF_ZERO
}

/// Charges one segment to `budget`: `false` when it is spent.
fn charge(budget: &mut usize) -> bool {
    match budget.checked_sub(1) {
        Some(left) => {
            *budget = left;
            true
        }
        None => false,
    }
}

/// The first segments a knot span is cut into.
const FIRST_SEGMENTS: usize = 16;

/// A surface the check handles: a B-spline net, or an offset of one by `d` over the net's
/// domain.
struct Checked {
    net: Nurbs,
    offset: Option<(f64, Extent2d)>,
}

impl Checked {
    /// `None` for any other kind, and for a surface (or an offset's base) that carries a
    /// procedural definition: the kernel evaluates that exactly, not its net, so a bound on
    /// the net would prove nothing about it (as `offset_executive::face` guards).
    fn of(k: &Kernel, s: &Surface) -> Option<Self> {
        if s.procedural_definition().is_some() {
            return None;
        }
        match s.kind() {
            SurfaceKind::BSpline(b) => Some(Self {
                net: Nurbs::of(b).ok()?,
                offset: None,
            }),
            SurfaceKind::OffsetSurface(o) => {
                if o.base_surface().procedural_definition().is_some() {
                    return None;
                }
                let SurfaceKind::BSpline(b) = o.base_surface().kind() else {
                    return None;
                };
                let d = o.offset_distance();
                let domain = o.base_surface().natural_uv_domain_with_nurb(k).ok()?;
                d.is_finite().then_some(())?;
                Some(Self {
                    net: Nurbs::of(b).ok()?,
                    offset: Some((d, domain)),
                })
            }
            _ => None,
        }
    }

    /// Whether the box lies where the bound holds.
    fn covers(&self, u: Ivl, v: Ivl) -> bool {
        self.offset.as_ref().is_none_or(|(_, dom)| {
            u.lo >= dom.u_min() && u.hi <= dom.u_max() && v.lo >= dom.v_min() && v.hi <= dom.v_max()
        })
    }
}

/// Whether `curve` over `interval` is proved within `tol` of each of `surfaces` (module
/// docs). `false` where it is not proved: the kinds are not checked, a closest point is not
/// found, an enclosure fails or a segment stays over `tol` after [`MAX_DEPTH`] halvings.
///
/// # Errors
///
/// [`SolidError::Cancelled`](crate::error::SolidError::Cancelled) when the kernel's cancel
/// token fires (polled once per segment); none from the checks themselves.
pub fn curve_on_surfaces(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    surfaces: [&Surface; 2],
    tol: f64,
) -> Result<bool> {
    // seeded feet first; where that is not proved and a seeded foot was used, the check
    // again with every foot solved globally, so the result is never short of theirs
    let mut seeded = false;
    let proved = check(
        k,
        curve,
        interval,
        surfaces,
        tol,
        Solve::Seeded,
        &mut seeded,
    )?;
    if proved || !seeded {
        return Ok(proved);
    }
    check(
        k,
        curve,
        interval,
        surfaces,
        tol,
        Solve::Global,
        &mut seeded,
    )
}

/// [`curve_on_surfaces`] with its feet found by `solve`; `seeded` is set when a foot came
/// from a local solve.
///
/// The two surfaces are checked one after the other, the second with the segments the
/// first left of one budget ([`MAX_SEGMENTS`]), the second only where the first proved the
/// curve. Where both are B-spline nets (or offsets of one), whose checks take milliseconds,
/// both are checked side by side ([`solidcore_kernel::work_out_beside`]), each with
/// the whole budget, and taken in that order: a check that used no more segments than the
/// serial one would have had left is the serial check (the budget changes nothing but where
/// a segment cannot be charged), so its answer is taken; one that used more is checked
/// again here with the segments left. The answer is the serial check's in every case.
///
/// # Errors
///
/// Those of [`curve_on_surfaces`].
fn check(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    surfaces: [&Surface; 2],
    tol: f64,
    solve: Solve,
    seeded: &mut bool,
) -> Result<bool> {
    if !(tol > 0.0 && interval.min().is_finite() && interval.max().is_finite()) {
        return Ok(false);
    }
    let Some(path) = CheckedPath::of(curve, interval) else {
        return Ok(false);
    };
    let mut budget = MAX_SEGMENTS;
    if let Some(beside) = surfaces_beside(k, &path, surfaces, tol, solve) {
        for (s, made) in surfaces.into_iter().zip(beside) {
            // (an error is taken only from a check that had the whole budget: with less, the
            // serial check may have stopped short of it)
            let serial = match made.answer() {
                Ok((_, _, used)) => *used <= budget,
                Err(_) => budget == MAX_SEGMENTS,
            };
            let (proved, s_seeded) = if serial {
                let (proved, s_seeded, used) = made.take(k)?;
                budget = budget.saturating_sub(used);
                (proved, s_seeded)
            } else {
                path.on(k, s, tol, solve, &mut budget)?
            };
            *seeded |= s_seeded;
            if !proved {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    for s in surfaces {
        let (proved, s_seeded) = path.on(k, s, tol, solve, &mut budget)?;
        *seeded |= s_seeded;
        if !proved {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Both surfaces' checks of `path` worked out side by side, each with the whole budget:
/// whether it proved the curve, whether a foot came from a local solve, and the segments it
/// used. `None` where they are worked out one after the other: either surface is not a net
/// (an analytic surface's check is closed form and quick, a bound a share of a
/// millisecond), or the kernel works alone.
#[allow(clippy::type_complexity)] // each check's answer as `check` takes it
fn surfaces_beside(
    k: &Kernel,
    path: &CheckedPath,
    surfaces: [&Surface; 2],
    tol: f64,
    solve: Solve,
) -> Option<Vec<solidcore_kernel::Beside<Result<(bool, bool, usize)>>>> {
    if solidcore_kernel::works_alone(k)
        || surfaces
            .iter()
            .any(|s| Analytic::of(s).is_some() || Checked::of(k, s).is_none())
    {
        return None;
    }
    solidcore_kernel::work_out_beside(k, surfaces.len(), |wk, i| {
        let s = surfaces.get(i).ok_or_else(|| {
            crate::error::SolidError::port_invariant(OP, "a surface past the two checked")
        })?;
        let mut budget = MAX_SEGMENTS;
        let (proved, seeded) = path.on(wk, s, tol, solve, &mut budget)?;
        Ok((proved, seeded, MAX_SEGMENTS.saturating_sub(budget)))
    })
}

/// The curve as the check evaluates it over its interval: a B-spline (an ellipse through its
/// rational NURB) inside its own domain, or a line's rounded segment.
struct CheckedPath<'a> {
    curve: &'a Curve,
    interval: Extent1d,
    nurbs: Option<NurbsCurve>,
    segment: Option<[V3<Ivl>; 2]>,
    /// A line on a net: its rounded segment as a degree 1 B-spline over `[0, 1]`, and the
    /// slack its ends' rounding takes (each coordinate within `e`, so a point within `2 e`).
    segment_curve: Option<(Curve, NurbsCurve, f64)>,
}

impl<'a> CheckedPath<'a> {
    /// `None` where no check can prove the curve over the (finite) interval: one past a
    /// B-spline's own domain `[u_p, u_n]` (past it a polynomial piece's continuation is not
    /// the curve).
    fn of(curve: &'a Curve, interval: Extent1d) -> Option<Self> {
        // the curve as the kernel evaluates it: a B-spline, an ellipse through its rational
        // NURB, a line by its analytic segment
        let nurbs = match curve.kind() {
            CurveKind::BSpline(bs) => NurbsCurve::of(bs).ok(),
            CurveKind::Ellipse(e) => NurbsCurve::of(&e.base).ok(),
            _ => None,
        };
        if let Some(cn) = &nurbs {
            let (&u0, &u1) = (cn.u.get(cn.p)?, cn.u.get(cn.n)?);
            if interval.min() < u0 || interval.max() > u1 {
                return None;
            }
        }
        let segment = match curve.kind() {
            CurveKind::Line(l) => l.segment_over(&interval).map(|[(p, e), (q, f)]| {
                let boxed = |p: Point3, e: f64| V3 {
                    x: Ivl::checked(p.x - e, p.x + e),
                    y: Ivl::checked(p.y - e, p.y + e),
                    z: Ivl::checked(p.z - e, p.z + e),
                };
                [boxed(p, e), boxed(q, f)]
            }),
            _ => None,
        };
        let segment_curve = match curve.kind() {
            CurveKind::Line(l) => l.segment_over(&interval).and_then(|[(p, e), (q, f)]| {
                let pw = [
                    CPoint::new(p.x, p.y, p.z, 1.0),
                    CPoint::new(q.x, q.y, q.z, 1.0),
                ];
                let bs = BSplineCurve::from_data(3, 1, 3, 1, &pw, &[0.0, 0.0, 1.0, 1.0]).ok()?;
                let sn = NurbsCurve::of(&bs).ok()?;
                let slack = round_up(2.0 * e.max(f));
                Some((Curve::from(bs), sn, slack))
            }),
            _ => None,
        };
        Some(Self {
            curve,
            interval,
            nurbs,
            segment,
            segment_curve,
        })
    }

    /// Whether the curve is proved within `tol` of `s`, the segments it examines charged to
    /// `budget`, and whether a foot came from a local solve.
    fn on(
        &self,
        k: &Kernel,
        s: &Surface,
        tol: f64,
        solve: Solve,
        budget: &mut usize,
    ) -> Result<(bool, bool)> {
        let interval = self.interval;
        if let Some(a) = Analytic::of(s) {
            let (path, over) = match (&self.nurbs, self.segment) {
                (Some(cn), _) => (Path::Nurbs(cn), interval),
                (None, Some(ends)) => (Path::Segment(ends), Extent1d::from_min_max(0.0, 1.0)),
                (None, None) => return Ok((false, false)),
            };
            // in the surface's own axes first, with segments of its own: where that proves
            // nothing, the check in world coordinates has every segment it had
            if let Some(local) = Local::of(&path, s) {
                let mut left = *budget;
                if local.on(k, over, tol, &mut left)? {
                    *budget = left;
                    return Ok((true, false));
                }
            }
            let proved = on_analytic(k, &path, &a, over, tol, budget)?;
            return Ok((proved, false));
        }
        match (&self.nurbs, &self.segment_curve, Checked::of(k, s)) {
            (Some(cn), _, Some(c)) => {
                // a flat face by the curve's control points first, as above
                let mut left = *budget;
                if c.offset.is_none() && hull::on_flat(k, cn, &c.net, interval, tol, &mut left)? {
                    *budget = left;
                    return Ok((true, false));
                }
                let mut feet = Feet::new(solve, tol);
                let proved = on_surface(k, cn, self.curve, s, &c, interval, &mut feet, budget)?;
                Ok((proved, feet.seeded))
            }
            // a line: its rounded segment, within the line's rounding less
            (None, Some((seg, sn, slack)), Some(c)) => {
                let unit = Extent1d::from_min_max(0.0, 1.0);
                let inner = round_down(tol - slack);
                let mut feet = Feet::new(solve, inner);
                let proved = inner > 0.0 && on_surface(k, sn, seg, s, &c, unit, &mut feet, budget)?;
                Ok((proved, feet.seeded))
            }
            _ => Ok((false, false)),
        }
    }
}

/// The net's crease lines: its distinct interior knots of multiplicity at least its degree
/// (one less for an offset, whose normal takes one more derivative), in u and in v. Across
/// one the surface's parameterisation is not continuously differentiable.
fn crease_lines(c: &Checked) -> (Vec<f64>, Vec<f64>) {
    let less = usize::from(c.offset.is_some());
    let lines = |knots: &[f64], p: usize| {
        let limit = p.saturating_sub(less).max(1);
        let interior = knots
            .get(p + 1..knots.len().saturating_sub(p + 1))
            .unwrap_or(&[]);
        let mut out: Vec<f64> = Vec::new();
        let mut run = 0;
        for (i, &x) in interior.iter().enumerate() {
            run = if i > 0 && interior.get(i - 1) == Some(&x) {
                run + 1
            } else {
                1
            };
            if run >= limit && out.last() != Some(&x) {
                out.push(x);
            }
        }
        out
    };
    (lines(&c.net.u, c.net.p), lines(&c.net.v, c.net.q))
}

/// The segment `[a, b]` with surface points `wa`, `wb` cut where the straight line between
/// them crosses a crease line: the nodes `(t, w)`, ends included, each cut point on its line
/// exactly (any surface point at a node gives the bound).
fn cut_at_creases(
    lines: &(Vec<f64>, Vec<f64>),
    a: f64,
    b: f64,
    wa: Point2,
    wb: Point2,
) -> Vec<(f64, Point2)> {
    let (mut sa, mut sb) = (wa, wb);
    let mut cuts: Vec<(f64, Point2)> = Vec::new();
    for (axis, ls) in [(0, &lines.0), (1, &lines.1)] {
        let (ca, cb) = if axis == 0 {
            (wa.x, wb.x)
        } else {
            (wa.y, wb.y)
        };
        for &l in ls {
            if !(ca.min(cb) < l && l < ca.max(cb)) {
                continue;
            }
            let lam = (l - ca) / (cb - ca);
            let on_line = |w: &mut Point2| {
                if axis == 0 {
                    w.x = l;
                } else {
                    w.y = l;
                }
            };
            // a crossing that rounds onto an end moves that end's point onto the line, in
            // `lam` or in its parameter `t` (a cut whose `t` rounds to `b` would leave a piece
            // of no length past it, which the bound cannot take; with the end's point on the
            // line, the piece before it runs up to the line and covers `t` to `b` itself)
            if lam.is_nan() || lam <= 0.0 || a + lam * (b - a) <= a {
                on_line(&mut sa);
                continue;
            }
            if lam >= 1.0 || a + lam * (b - a) >= b {
                on_line(&mut sb);
                continue;
            }
            let w = if axis == 0 {
                Point2::new(l, wa.y + lam * (wb.y - wa.y))
            } else {
                Point2::new(wa.x + lam * (wb.x - wa.x), l)
            };
            cuts.push((lam, w));
        }
    }
    cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut nodes = vec![(a, sa)];
    for (lam, w) in cuts {
        nodes.push((a + lam * (b - a), w));
    }
    nodes.push((b, sb));
    nodes
}

/// The segment `[a, b]` with surface points `wa`, `wb` split where it runs across the net's
/// parameter domain the short way round, through a seam: where `wa` and `wb` lie more than
/// half the domain apart in a coordinate, the line from `wa` to `wb` shifted by the
/// domain's length is cut where it crosses the domain's edge, the first piece ending on
/// that edge and the second starting on the opposite one, at the same parameter `t` (each
/// piece is bounded on its own, so its ends need only be surface points; a surface not
/// closed there leaves a gap the bound does not prove). Pieces `(ta, pa, tb, pb)`.
fn split_at_seams(
    net: &Nurbs,
    a: f64,
    b: f64,
    wa: Point2,
    wb: Point2,
) -> Vec<(f64, Point2, f64, Point2)> {
    let mut pieces = vec![(a, wa, b, wb)];
    for axis in [0, 1] {
        let (knots, deg, n) = if axis == 0 {
            (&net.u, net.p, net.nu)
        } else {
            (&net.v, net.q, net.nv)
        };
        let (Some(&d0), Some(&d1)) = (knots.get(deg), knots.get(n)) else {
            continue;
        };
        let len = d1 - d0;
        let coord = |w: Point2| if axis == 0 { w.x } else { w.y };
        let mut out = Vec::new();
        for (ta, pa, tb, pb) in pieces {
            let (ca, cb) = (coord(pa), coord(pb));
            if !(len > 0.0 && (cb - ca).abs() > 0.5 * len) {
                out.push((ta, pa, tb, pb));
                continue;
            }
            // up through d1 into d0, or down through d0 into d1
            let (shifted, leave, enter) = if cb < ca {
                (cb + len, d1, d0)
            } else {
                (cb - len, d0, d1)
            };
            let lam = (leave - ca) / (shifted - ca);
            let (oa, ob) = if axis == 0 {
                (pa.y, pb.y)
            } else {
                (pa.x, pb.x)
            };
            let at = |c: f64, other: f64| {
                if axis == 0 {
                    Point2::new(c, other)
                } else {
                    Point2::new(other, c)
                }
            };
            // a crossing at an end: that end is taken on the seam's other edge instead
            if lam.is_nan() || lam <= 0.0 {
                out.push((ta, at(enter, oa), tb, pb));
                continue;
            }
            if lam >= 1.0 {
                out.push((ta, pa, tb, at(leave, ob)));
                continue;
            }
            let t = ta + lam * (tb - ta);
            let other = oa + lam * (ob - oa);
            out.push((ta, pa, t, at(leave, other)));
            out.push((t, at(enter, other), tb, pb));
        }
        pieces = out;
    }
    pieces
}

/// Whether the parameter box of `p`, `q` holds no crease line inside it (it lies in one
/// closed patch).
fn in_one_patch(lines: &(Vec<f64>, Vec<f64>), p: Point2, q: Point2) -> bool {
    let open = |ls: &[f64], x: f64, y: f64| ls.iter().all(|&l| !(x.min(y) < l && l < x.max(y)));
    open(&lines.0, p.x, q.x) && open(&lines.1, p.y, q.y)
}

/// The surface parameters of the surface point nearest the curve's at `t` (a seam or a pole
/// has several), `None` where none is found.
///
/// # Errors
///
/// A cancellation or an unported dependency of the evaluation or the closest-point
/// solve (see [`ignored`]); any other failure is `None` (the segment is not proved).
fn feet_at(k: &Kernel, s: &Surface, t: f64, curve: &Curve) -> Result<Option<Vec<Point2>>> {
    let Some(p) = ignored(curve.evaluate_point(k, t))? else {
        return Ok(None);
    };
    let Some(cp) = ignored(surface_closest_point(k, s, p))? else {
        return Ok(None);
    };
    Ok(Some(cp.uvs))
}

/// Of the parameters `uvs` of one surface point, the one nearest `near` when given (so a
/// segment's two feet are taken on the same side of a seam), else the first; finite ones
/// only.
fn pick_foot(uvs: &[Point2], near: Option<Point2>) -> Option<Point2> {
    let finite = |uv: &&Point2| uv.x.is_finite() && uv.y.is_finite();
    match near {
        None => uvs.iter().find(finite).copied(),
        Some(w) => uvs
            .iter()
            .filter(finite)
            .min_by(|x, y| x.distance(w).total_cmp(&y.distance(w)))
            .copied(),
    }
}

/// How [`Feet`] finds the surface point nearest the curve's (not upstream).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Solve {
    /// The global closest-point solve at every parameter ([`feet_at`]).
    Global,
    /// A local solve from the foot found at the nearest parameter already solved, where
    /// there is one, it converges and its point lies within the check's distance; the
    /// global solve otherwise.
    Seeded,
}

/// A curve parameter ordered by its value, to find the nearest one solved.
#[derive(Clone, Copy, PartialEq)]
struct ByValue(f64);

impl Eq for ByValue {}

impl PartialOrd for ByValue {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ByValue {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// The closest points one [`on_surface`] check has found, by the curve parameter's bits
/// (not upstream). Neighbouring segments share their ends, and a halved segment its
/// parent's: each point is solved for once. The memo holds what [`feet_at`] returned (or
/// the one seeded foot), so a foot is picked from the same parameters as without it.
struct Feet {
    found: std::collections::HashMap<u64, Option<Vec<Point2>>>,
    /// The first foot at each parameter solved, by value: the seeds of [`Solve::Seeded`].
    by_value: std::collections::BTreeMap<ByValue, Point2>,
    solve: Solve,
    /// The check's distance: a seeded foot farther than it is solved again globally.
    tol: f64,
    /// The surface's parameter domain, for the local solve (found on first use).
    domain: Option<Extent2d>,
    /// Whether any foot came from a local solve.
    seeded: bool,
}

impl Feet {
    fn new(solve: Solve, tol: f64) -> Self {
        Self {
            found: std::collections::HashMap::new(),
            by_value: std::collections::BTreeMap::new(),
            solve,
            tol,
            domain: None,
            seeded: false,
        }
    }

    /// A surface parameter of the surface point nearest the curve's at `t` ([`feet_at`],
    /// [`pick_foot`]; a seeded foot, see [`Solve`]), `None` where none is found.
    ///
    /// # Errors
    ///
    /// Those of [`feet_at`] and the local solve.
    fn foot(
        &mut self,
        k: &Kernel,
        s: &Surface,
        t: f64,
        curve: &Curve,
        near: Option<Point2>,
    ) -> Result<Option<Point2>> {
        let key = t.to_bits();
        if !self.found.contains_key(&key) {
            let uvs = match self.seeded_foot(k, s, t, curve)? {
                Some(uv) => {
                    self.seeded = true;
                    Some(vec![uv])
                }
                None => feet_at(k, s, t, curve)?,
            };
            if let Some(&uv) = uvs.as_deref().and_then(<[Point2]>::first) {
                self.by_value.insert(ByValue(t), uv);
            }
            self.found.insert(key, uvs);
        }
        Ok(self
            .found
            .get(&key)
            .and_then(Option::as_deref)
            .and_then(|uvs| pick_foot(uvs, near)))
    }

    /// Under [`Solve::Seeded`], the local solve's foot at `t` from the foot at the nearest
    /// parameter solved; `None` where there is none, the solve does not converge or its
    /// point lies farther than `tol` (the caller solves globally then).
    ///
    /// # Errors
    ///
    /// A cancellation or an unported dependency (see [`ignored`]).
    fn seeded_foot(
        &mut self,
        k: &Kernel,
        s: &Surface,
        t: f64,
        curve: &Curve,
    ) -> Result<Option<Point2>> {
        if self.solve == Solve::Global {
            return Ok(None);
        }
        let below = self.by_value.range(..ByValue(t)).next_back();
        let above = self.by_value.range(ByValue(t)..).next();
        let Some(seed) = below
            .into_iter()
            .chain(above)
            .min_by(|x, y| (x.0 .0 - t).abs().total_cmp(&(y.0 .0 - t).abs()))
            .map(|(_, uv)| *uv)
        else {
            return Ok(None);
        };
        let Some(p) = ignored(curve.evaluate_point(k, t))? else {
            return Ok(None);
        };
        if self.domain.is_none() {
            self.domain = ignored(s.natural_uv_domain_with_nurb(k))?;
        }
        let Some(domain) = self.domain else {
            return Ok(None);
        };
        let Some(r) = ignored(s.local_point_solve::<NoObject>(
            k,
            &domain,
            SolverOperation::Normalize,
            p,
            seed,
        ))?
        else {
            return Ok(None);
        };
        // (the solve's value is its point's distance from the curve's)
        if !(r.found && r.solution.start.solution_value <= self.tol) {
            return Ok(None);
        }
        let (Ok(u), Ok(v)) = (r.solution.start.param(0), r.solution.start.param(1)) else {
            return Ok(None);
        };
        let uv = Point2::new(u, v);
        Ok((uv.x.is_finite() && uv.y.is_finite()).then_some(uv))
    }
}

type IV3 = V3<Ivl>;

/// An upper bound of `|v|`, rounding included.
fn norm_up(v: IV3) -> f64 {
    let (x, y, z) = (v.x.mag(), v.y.mag(), v.z.mag());
    round_up(round_up(round_up(x * x + y * y) + z * z).sqrt())
}

/// A lower bound of `|v|`, rounding included (0 where it is not proved positive).
fn norm_down(v: IV3) -> f64 {
    let sq = |c: Ivl| {
        if c.lo > 0.0 {
            round_down(c.lo * c.lo)
        } else if c.hi < 0.0 {
            round_down(c.hi * c.hi)
        } else {
            0.0
        }
    };
    let s = round_down(round_down(sq(v.x) + sq(v.y)) + sq(v.z));
    if s > 0.0 {
        round_down(s.sqrt())
    } else {
        0.0
    }
}

fn add(a: IV3, b: IV3) -> IV3 {
    V3 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
    }
}

fn sub(a: IV3, b: IV3) -> IV3 {
    V3 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
    }
}

fn scale(a: IV3, c: Ivl) -> IV3 {
    V3 {
        x: a.x * c,
        y: a.y * c,
        z: a.z * c,
    }
}

fn cross(a: IV3, b: IV3) -> IV3 {
    V3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

/// An upper bound of `|C(t) - O(w)|`, `None` where an enclosure fails.
fn gap_at(cn: &NurbsCurve, c: &Checked, t: f64, w: Point2) -> Option<f64> {
    let (u, v) = (Ivl::from(w.x), Ivl::from(w.y));
    if !c.covers(u, v) {
        return None;
    }
    let cv = *curve_derivs_over(cn, Ivl::from(t), 0, None).ok()?.first()?;
    let order = usize::from(c.offset.is_some());
    let p = partials_over(&c.net, u, v, order).ok().flatten()?;
    let mut sp = p.at(0, 0);
    if let Some((d, _)) = c.offset {
        let n = cross(p.at(1, 0), p.at(0, 1));
        if !normal_as_offset(norm_down(n)) {
            return None;
        }
        let len = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
        let unit = V3 {
            x: n.x / len,
            y: n.y / len,
            z: n.z / len,
        };
        sp = add(sp, scale(unit, Ivl::from(d)));
    }
    let g = norm_up(sub(cv, sp));
    g.is_finite().then_some(g)
}

/// An upper bound of `h^2 / 8 sup |g''|` over the segment (module docs); `curve` is set to
/// the lower bound of `|C''|` over `[a, b]` its enclosure gives (for [`bend_low`]).
fn bend(
    cn: &NurbsCurve,
    c: &Checked,
    a: f64,
    b: f64,
    wa: Point2,
    wb: Point2,
    curve: &mut Option<CurveBend>,
) -> Option<f64> {
    let (u, v) = (
        Ivl::new(wa.x.min(wb.x), wa.x.max(wb.x)),
        Ivl::new(wa.y.min(wb.y), wa.y.max(wb.y)),
    );
    if !c.covers(u, v) {
        return None;
    }
    let c2 = *curve_derivs_over(cn, Ivl::new(a, b), 2, None)
        .ok()?
        .get(2)?;
    *curve = Some((a, b, norm_down(c2)));
    let order = if c.offset.is_some() { 3 } else { 2 };
    let p = partials_over(&c.net, u, v, order).ok().flatten()?;
    let (du, dv) = (
        Ivl::from(wb.x) - Ivl::from(wa.x),
        Ivl::from(wb.y) - Ivl::from(wa.y),
    );
    let h = Ivl::from(b) - Ivl::from(a);
    let two = Ivl::from(2.0);
    // second derivative along w of a field F with partials F_u, F_v and second ones, times
    // h^2: F_uu du^2 + 2 F_uv du dv + F_vv dv^2
    let quad = |uu: IV3, uv: IV3, vv: IV3| {
        add(
            add(scale(uu, du * du), scale(uv, two * du * dv)),
            scale(vv, dv * dv),
        )
    };
    let s2 = quad(p.at(2, 0), p.at(1, 1), p.at(0, 2));
    let g = sub(scale(c2, h * h), s2);
    let mut extra = 0.0;
    if let Some((dist, _)) = c.offset {
        let (su, sv) = (p.at(1, 0), p.at(0, 1));
        let r = norm_down(cross(su, sv));
        if !normal_as_offset(r) {
            return None;
        }
        // first and second derivatives of N = S_u x S_v along w, times h and h^2
        let su1 = add(scale(p.at(2, 0), du), scale(p.at(1, 1), dv));
        let sv1 = add(scale(p.at(1, 1), du), scale(p.at(0, 2), dv));
        let n1 = add(cross(su1, sv), cross(su, sv1));
        let su2 = quad(p.at(3, 0), p.at(2, 1), p.at(1, 2));
        let sv2 = quad(p.at(2, 1), p.at(1, 2), p.at(0, 3));
        let n2 = add(
            add(cross(su2, sv), scale(cross(su1, sv1), two)),
            cross(su, sv2),
        );
        let (n1m, n2m) = (norm_up(n1), norm_up(n2));
        // |n''| h^2 <= 2 |N''| h^2 / r + 5 (|N'| h)^2 / r^2
        let nn = round_up(
            round_up(2.0 * n2m / r) + round_up(5.0 * round_up(n1m * n1m) / round_up(r * r)),
        );
        extra = round_up(dist.abs() * nn);
    }
    let bound = round_up(round_up(norm_up(g) + extra) / 8.0);
    bound.is_finite().then_some(bound)
}

/// The net's second partial `S_uv`, enclosed, where the net's second partials are the same at
/// every point: a non-rational net of degree 1 by 1 with one span (a flat or bilinear face),
/// where `S_uu = S_vv = 0` and `S_uv = (P11 - P10 - P01 + P00) / ((u1 - u0)(v1 - v0))`.
fn bilinear_twist(net: &Nurbs) -> Option<IV3> {
    if !(net.p == 1 && net.q == 1 && net.nu == 2 && net.nv == 2) {
        return None;
    }
    let pt = |i: usize| -> Option<IV3> {
        let c = net.pw.get(4 * i..4 * i + 4)?;
        (c.get(3) == Some(&1.0)).then_some(V3 {
            x: Ivl::from(*c.first()?),
            y: Ivl::from(*c.get(1)?),
            z: Ivl::from(*c.get(2)?),
        })
    };
    // u-major: P00, P01, P10, P11
    let (p00, p01, p10, p11) = (pt(0)?, pt(1)?, pt(2)?, pt(3)?);
    let k = |kn: &[f64], i: usize| kn.get(i).map(|&x| Ivl::from(x));
    let area = (k(&net.u, 2)? - k(&net.u, 1)?) * (k(&net.v, 2)? - k(&net.v, 1)?);
    let twist = sub(add(p11, p00), add(p10, p01));
    Some(V3 {
        x: twist.x / area,
        y: twist.y / area,
        z: twist.z / area,
    })
}

/// A lower bound of `|C''|` over `[a, b]`: `(a, b, low)`, from an enclosure of `C''` there.
type CurveBend = (f64, f64, f64);

/// The first of `known` whose interval holds `[a, b]`.
fn bend_over(known: [Option<CurveBend>; 2], a: f64, b: f64) -> Option<CurveBend> {
    known
        .into_iter()
        .flatten()
        .find(|&(lo, hi, _)| lo <= a && b <= hi)
}

/// A lower bound of [`bend`] on a net of constant second partials (`S_uv` = `twist`, the
/// others 0): `(c2 h^2 - |2 S_uv du dv|) / 8`, `c2` a lower bound of `|C''|` over an interval
/// holding `[a, b]`; 0 where that is not positive.
///
/// On such a net `g'' h^2 = C''(t) h^2 - 2 S_uv du dv` at every `t` in `[a, b]`, so
/// `|g''| h^2 >= c2 h^2 - |2 S_uv du dv|` there. [`bend`] encloses that exact value and
/// returns at least `norm_up(...) / 8` of it (an offset's term only adds), so with
/// `round_down(max(ga, gb) + low) > tol` the segment fails [`bend`]'s test too
/// (`round_up(max(ga, gb) + e) > tol`, or no `e`): the result, the halvings and the feet
/// solved are the same as without it.
fn bend_low(c2: f64, twist: IV3, a: f64, b: f64, wa: Point2, wb: Point2) -> f64 {
    let (du, dv) = (
        Ivl::from(wb.x) - Ivl::from(wa.x),
        Ivl::from(wb.y) - Ivl::from(wa.y),
    );
    let h = (Ivl::from(b) - Ivl::from(a)).lo.max(0.0);
    let twist_up = norm_up(scale(twist, Ivl::from(2.0) * du * dv));
    let low = round_down(round_down(round_down(c2 * round_down(h * h)) - twist_up) / 8.0);
    if low.is_finite() && low > 0.0 {
        low
    } else {
        0.0
    }
}

/// The curve's knots inside `interval` and the interval's ends, ascending: between two
/// neighbours the curve is one polynomial piece.
fn knot_spans(cn: &NurbsCurve, interval: Extent1d) -> Vec<f64> {
    let (lo, hi) = (interval.min(), interval.max());
    let mut cuts = vec![lo];
    for &u in &cn.u {
        if u > lo && u < hi && cuts.last().is_some_and(|&l| u > l) {
            cuts.push(u);
        }
    }
    cuts.push(hi);
    cuts
}

/// Whether the curve is proved within `feet.tol` of one surface over `interval`, within
/// the segment `budget`.
#[allow(clippy::too_many_arguments)] // the curve both ways, the surface both ways, the budget
fn on_surface(
    k: &Kernel,
    cn: &NurbsCurve,
    curve: &Curve,
    s: &Surface,
    c: &Checked,
    interval: Extent1d,
    feet: &mut Feet,
    budget: &mut usize,
) -> Result<bool> {
    let tol = feet.tol;
    let lines = crease_lines(c);
    let twist = bilinear_twist(&c.net);
    // (`gap_at` by its arguments' bits: a segment's ends are its pieces' first and last
    // nodes, and its neighbour's ends; the bound is a function of them alone)
    let mut gaps: std::collections::HashMap<(u64, u64, u64), Option<f64>> =
        std::collections::HashMap::new();
    let mut gap = |t: f64, w: Point2| {
        *gaps
            .entry((t.to_bits(), w.x.to_bits(), w.y.to_bits()))
            .or_insert_with(|| gap_at(cn, c, t, w))
    };
    for span in knot_spans(cn, interval).windows(2) {
        let [a0, b0] = span else { continue };
        // each segment with a lower bound of `|C''|` over an interval holding it, where the
        // net's second partials are constant (`bend_low`): over the first segments from the
        // curve, after that from the `bend` of the segment halved
        let mut stack: Vec<(f64, f64, u32, Option<CurveBend>)> = Vec::new();
        for i in (0..FIRST_SEGMENTS).rev() {
            let f = |j: usize| {
                if j == FIRST_SEGMENTS {
                    *b0
                } else {
                    a0 + (b0 - a0) * (j as f64) / (FIRST_SEGMENTS as f64)
                }
            };
            let (a, b) = (f(i), f(i + 1));
            let known = twist
                .and_then(|_| curve_derivs_over(cn, Ivl::new(a.min(b), a.max(b)), 2, None).ok())
                .and_then(|d| d.get(2).map(|&c2| (a, b, norm_down(c2))));
            stack.push((a, b, 0, known));
        }
        while let Some((a, b, depth, known)) = stack.pop() {
            k.check_cancelled(OP)?;
            if !charge(budget) {
                return Ok(false);
            }
            let Some(wa) = feet.foot(k, s, a, curve, None)? else {
                return Ok(false);
            };
            let Some(wb) = feet.foot(k, s, b, curve, Some(wa))? else {
                return Ok(false);
            };
            match (gap(a, wa), gap(b, wb)) {
                (Some(ga), Some(gb)) if ga.max(gb) > tol => return Ok(false),
                (Some(_), Some(_)) => {}
                _ => return Ok(false),
            }
            // each piece across the seams and between crease lines on its own (its `g` is
            // smooth there)
            let mut ok = true;
            let mut seen: Option<CurveBend> = None;
            for (ta, pa, tb, pb) in split_at_seams(&c.net, a, b, wa, wb) {
                let nodes = cut_at_creases(&lines, ta, tb, pa, pb);
                ok = ok
                    && nodes.windows(2).all(|w| {
                        let [(ta, pa), (tb, pb)] = w else {
                            return false;
                        };
                        ta < tb
                            && in_one_patch(&lines, *pa, *pb)
                            && match (gap(*ta, *pa), gap(*tb, *pb)) {
                                // a piece `bend_low` already puts over `tol` fails `bend`
                                // too
                                (Some(ga), Some(gb)) => {
                                    // the difference itself first (`hull`): where the
                                    // curve runs along the net it needs no halving
                                    if c.offset.is_none()
                                        && hull::along(cn, &c.net, *ta, *tb, *pa, *pb)
                                            .is_some_and(|e| e <= tol)
                                    {
                                        return true;
                                    }
                                    let m = ga.max(gb);
                                    let low = twist
                                        .zip(bend_over([known, None], *ta, *tb))
                                        .map_or(0.0, |(t, (_, _, c2))| {
                                            bend_low(c2, t, *ta, *tb, *pa, *pb)
                                        });
                                    round_down(m + low) <= tol
                                        && bend(cn, c, *ta, *tb, *pa, *pb, &mut seen)
                                            .is_some_and(|e| round_up(m + e) <= tol)
                                }
                                _ => false,
                            }
                    });
            }
            if ok {
                continue;
            }
            let m = 0.5 * (a + b);
            if depth >= MAX_DEPTH || !(a < m && m < b) {
                return Ok(false);
            }
            let halves = [seen, known];
            stack.push((m, b, depth + 1, bend_over(halves, m, b)));
            stack.push((a, m, depth + 1, bend_over(halves, a, m)));
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::nurbs::b_spline_surface::p1::BSplineSurface;

    /// The plane z = `z` over `[0, 10]^2` as a bilinear B-spline in `[0, 1]^2`.
    fn plane(z: f64) -> Surface {
        let pw = vec![
            vec![
                CPoint::new(0.0, 0.0, z, 1.0),
                CPoint::new(0.0, 10.0, z, 1.0),
            ],
            vec![
                CPoint::new(10.0, 0.0, z, 1.0),
                CPoint::new(10.0, 10.0, z, 1.0),
            ],
        ];
        Surface::from(
            BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &pw, &[0., 0., 1., 1.], &[0., 0., 1., 1.])
                .expect("plane"),
        )
    }

    /// A cubic arc in z = `z` from (1, 1) to (9, 9), bulging to y = 6 at its middle.
    fn arc(z: f64) -> Curve {
        let pts = [
            CPoint::new(1.0, 1.0, z, 1.0),
            CPoint::new(3.0, 6.0, z, 1.0),
            CPoint::new(7.0, 9.0, z, 1.0),
            CPoint::new(9.0, 9.0, z, 1.0),
        ];
        Curve::from(
            BSplineCurve::from_data(3, 3, 7, 3, &pts, &[0., 0., 0., 0., 1., 1., 1., 1.])
                .expect("arc"),
        )
    }

    /// A crease crossing whose `t` rounds onto the segment's end (#21301: the tilted
    /// cylinder's exact ellipse ends its quarter at `t = 1.25000000772715891`, where its
    /// foot `u = 0.5` lies one ulp below the net's crease line `0.5000000000000001`): the
    /// end's point moves onto the line and no piece of no length is left. Before, the cut
    /// at `t = b` left one that no halving could prove.
    #[test]
    fn a_crease_crossing_that_rounds_onto_the_end_moves_the_end() {
        let l = 0.500_000_000_000_000_1;
        let lines = (vec![l], Vec::new());
        // the last of the probe's halvings toward the knot, and its two feet
        let (a, b) = (1.250_000_007_727_144_7, 1.250_000_007_727_158_9);
        let (wa, wb) = (
            Point2::new(0.500_000_000_000_014_2, 0.202_352_441_727_733_23),
            Point2::new(0.5, 0.202_352_441_727_736_6),
        );
        let lam = (l - wa.x) / (wb.x - wa.x);
        assert!(lam < 1.0 && a + lam * (b - a) == b, "the case: lam {lam}");
        let nodes = cut_at_creases(&lines, a, b, wa, wb);
        assert_eq!(nodes.len(), 2, "{nodes:?}");
        assert_eq!(nodes[0], (a, wa));
        assert_eq!(nodes[1], (b, Point2::new(l, wb.y)));
        assert!(in_one_patch(&lines, nodes[0].1, nodes[1].1));
        // the mirror case at the start
        let (a, b) = (1.0, 1.0 + det::powi(2f64, -40));
        let (wa, wb) = (Point2::new(0.5, 0.2), Point2::new(0.508, 0.2));
        let lam = (l - wa.x) / (wb.x - wa.x);
        assert!(lam > 0.0 && a + lam * (b - a) == a, "the case: lam {lam}");
        let nodes = cut_at_creases(&lines, a, b, wa, wb);
        assert_eq!(nodes.len(), 2, "{nodes:?}");
        assert_eq!(nodes[0], (a, Point2::new(l, wa.y)));
        assert_eq!(nodes[1], (b, wb));
        // a crossing inside the segment is still cut there
        let nodes = cut_at_creases(
            &lines,
            0.0,
            1.0,
            Point2::new(0.4, 0.2),
            Point2::new(0.6, 0.2),
        );
        assert_eq!(nodes.len(), 3, "{nodes:?}");
        assert!(nodes[0].0 < nodes[1].0 && nodes[1].0 < nodes[2].0);
        assert_eq!(nodes[1].1.x, l);
    }

    #[test]
    fn a_curve_in_both_planes_is_proved_and_one_off_them_is_not() {
        let k = Kernel::default();
        let (a, b) = (plane(0.0), plane(0.0));
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        assert!(curve_on_surfaces(&k, &arc(0.0), ivl, [&a, &b], 1e-6).expect("check"));
        // 1e-3 off one of them
        let c = plane(1e-3);
        assert!(!curve_on_surfaces(&k, &arc(0.0), ivl, [&a, &c], 1e-6).expect("check"));
        // within a looser distance it is proved again
        assert!(curve_on_surfaces(&k, &arc(0.0), ivl, [&a, &c], 2e-3).expect("check"));
    }

    /// The two nets' checks worked out side by side give what the checks one after the
    /// other give (a kernel whose cancel token counts its polls works alone), proved or not.
    #[test]
    fn nets_checked_side_by_side_answer_as_one_after_the_other() {
        let beside = Kernel::default();
        let mut alone = Kernel::default();
        alone.set_cancel_token(crate::kernel::CancelToken::after_polls(u64::MAX));
        assert!(solidcore_kernel::works_alone(&alone));
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let (a, c) = (plane(0.0), plane(1e-3));
        for (s, tol) in [(&a, 1e-6), (&c, 1e-6), (&c, 2e-3), (&c, 9e-4)] {
            for curve in [arc(0.0), arc(5e-4)] {
                let one = curve_on_surfaces(&alone, &curve, ivl, [&a, s], tol).expect("alone");
                let two = curve_on_surfaces(&beside, &curve, ivl, [&a, s], tol).expect("beside");
                assert_eq!(one, two, "tol {tol}");
                let one = curve_on_surfaces(&alone, &curve, ivl, [s, &a], tol).expect("alone");
                let two = curve_on_surfaces(&beside, &curve, ivl, [s, &a], tol).expect("beside");
                assert_eq!(one, two, "tol {tol}, swapped");
            }
        }
    }

    /// A line on a net is checked by its rounded segment.
    #[test]
    fn a_line_on_a_net_is_proved_and_one_off_it_is_not() {
        use crate::curve::line::Line;
        let k = Kernel::default();
        let line = |z: f64| {
            let l = Line::create_line_segment(
                3,
                Point3::new(1.0, 2.0, z),
                Point3::new(8.0, 9.0, z),
                None,
            )
            .expect("line");
            let c = Curve::from(l);
            let ivl = c.natural_interval();
            (c, ivl)
        };
        let a = plane(0.0);
        let (l, ivl) = line(0.0);
        assert!(curve_on_surfaces(&k, &l, ivl, [&a, &a], 1e-6).expect("check"));
        let (l, ivl) = line(1e-3);
        assert!(!curve_on_surfaces(&k, &l, ivl, [&a, &a], 1e-6).expect("check"));
    }

    /// A bilinear net folded along u = 1/2 (z = 0 for x <= 5, z = x - 5 beyond), and a
    /// polyline on it crossing the fold at (5, 5, 0), its knot there (the parameter where
    /// its segments meet).
    fn folded_and_polyline(off: f64) -> (Surface, Curve) {
        let pw = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.0, 1.0),
                CPoint::new(0.0, 10.0, 0.0, 1.0),
            ],
            vec![
                CPoint::new(5.0, 0.0, 0.0, 1.0),
                CPoint::new(5.0, 10.0, 0.0, 1.0),
            ],
            vec![
                CPoint::new(10.0, 0.0, 5.0, 1.0),
                CPoint::new(10.0, 10.0, 5.0, 1.0),
            ],
        ];
        let s = Surface::from(
            BSplineSurface::from_data(
                2,
                1,
                1,
                1,
                4,
                3,
                &pw,
                &[0., 0., 0.5, 1., 1.],
                &[0., 0., 1., 1.],
            )
            .expect("folded"),
        );
        let pts = [
            CPoint::new(1.0, 3.0, 0.0, 1.0),
            CPoint::new(5.0, 5.0, off, 1.0),
            CPoint::new(9.0, 7.0, 4.0, 1.0),
        ];
        let c = Curve::from(
            BSplineCurve::from_data(3, 2, 4, 1, &pts, &[0., 0., 0.5, 1., 1.]).expect("polyline"),
        );
        (s, c)
    }

    /// A curve crossing a crease of its net is checked piece by piece, cut where its
    /// parameter line crosses the crease: proved on the fold, not 1e-3 off it.
    #[test]
    fn a_curve_across_a_crease_is_checked_piece_by_piece() {
        let k = Kernel::default();
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let (s, c) = folded_and_polyline(0.0);
        assert!(curve_on_surfaces(&k, &c, ivl, [&s, &s], 1e-6).expect("check"));
        let (s, c) = folded_and_polyline(1e-3);
        assert!(!curve_on_surfaces(&k, &c, ivl, [&s, &s], 1e-6).expect("check"));
    }

    /// A circle of radius `r` about the point 7 up the axis `z = x X y` from `at`, the flat net
    /// it lies in (its border 5% outside the circle's box) and the net of the cylinder it is
    /// a section of, all as a kernel's extended offset faces are stored.
    fn rim_on_nets(at: Point3, x: Point3, y: Point3, r: f64) -> (Curve, Surface, Surface) {
        let z = x.cross(y);
        let h = 0.5_f64.sqrt();
        let k01 = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
        // the square about the circle, corner and mid-side by turns: a quarter each arc
        let square = [
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
            (1.0, 0.0),
        ];
        let row = |up: f64| -> Vec<CPoint> {
            let point = |(i, (a, b)): (usize, (f64, f64))| {
                let w = if i % 2 == 0 { 1.0 } else { h };
                let p = at + x * (a * r) + y * (b * r) + z * up;
                CPoint::new(p.x * w, p.y * w, p.z * w, w)
            };
            square.into_iter().enumerate().map(point).collect()
        };
        let circle = BSplineCurve::from_data(3, 8, 11, 2, &row(7.0), &k01).expect("circle");
        let (low, high) = (row(-3.0 - r), row(20.0 + r));
        let wall: Vec<Vec<CPoint>> = low.into_iter().zip(high).map(|(a, b)| vec![a, b]).collect();
        let v = [0.0, 0.0, 1.0, 1.0];
        let wall = BSplineSurface::from_data(8, 1, 2, 1, 11, 3, &wall, &k01, &v).expect("wall");
        let corner = |a: f64, b: f64| {
            let p = at + x * (a * 1.05 * r) + y * (b * 1.05 * r) + z * 7.0;
            CPoint::new(p.x, p.y, p.z, 1.0)
        };
        let flat = [
            vec![corner(-1.0, -1.0), corner(-1.0, 1.0)],
            vec![corner(1.0, -1.0), corner(1.0, 1.0)],
        ];
        let flat = BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &flat, &v, &v).expect("flat");
        (
            Curve::from(circle),
            Surface::from(flat),
            Surface::from(wall),
        )
    }

    /// The rim between a flat face and a cylinder, both B-spline nets, takes few segments to
    /// prove on each whatever its size, at the origin and far out, square to the world or
    /// leaning. A 20 m one took 16,000 on the cylinder and ran out of them on the flat face.
    /// The distance is held: a rim 0.9 of it off is proved, one 1.1 of it off is not.
    #[test]
    fn a_rim_on_nets_takes_few_segments_at_every_size() {
        let k = Kernel::default();
        let tol = 1e-5;
        let third = 1.0 / 3.0;
        let square = (Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0));
        let leaning = (
            Point3::new(2.0 * third, -2.0 * third, third),
            Point3::new(third, 2.0 * third, 2.0 * third),
        );
        for (x, y) in [square, leaning] {
            for far in [0.0, 10_000.0] {
                for r in [8.0, 200.0, 20_000.0] {
                    let at = Point3::new(far, -far, 0.3 * far);
                    let (_, flat, wall) = rim_on_nets(at, x, y, r);
                    let on = |c: &Curve, s: &Surface| {
                        let path = CheckedPath::of(c, c.natural_interval()).expect("path");
                        let mut budget = MAX_SEGMENTS;
                        let (proved, _) = path
                            .on(&k, s, tol, Solve::Seeded, &mut budget)
                            .expect("check");
                        (proved, MAX_SEGMENTS - budget)
                    };
                    let row = format!("{x:?} {far} out, radius {r}");
                    let z = x.cross(y);
                    for (s, off) in [(&flat, z), (&wall, x)] {
                        for (f, proved) in [(0.0, true), (0.9, true), (1.1, false)] {
                            let (rim, _, _) = rim_on_nets(at + off * (f * tol), x, y, r);
                            let (got, used) = on(&rim, s);
                            assert_eq!(got, proved, "{row}: {f} off, {used} segments");
                            assert!(used <= 128, "{row}: {f} off, {used} segments");
                        }
                    }
                }
            }
        }
    }

    /// A flat face ends at its border: a circle reaching past it is not proved, and one that
    /// stays inside is, though its control points lie outside.
    #[test]
    fn a_circle_past_a_flat_nets_border_is_not_proved() {
        let k = Kernel::default();
        // (the square to the world [-1.05 r, 1.05 r]^2, the circle's own control square turned)
        let (x, y) = (Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0));
        let turned = (Point3::new(0.6, 0.8, 0.0), Point3::new(-0.8, 0.6, 0.0));
        let (_, flat, _) = rim_on_nets(Point3::ZERO, x, y, 100.0);
        for (r, proved) in [(100.0, true), (104.99, true), (105.01, false)] {
            let (rim, _, _) = rim_on_nets(Point3::ZERO, turned.0, turned.1, r);
            let ivl = rim.natural_interval();
            let got = curve_on_surfaces(&k, &rim, ivl, [&flat, &flat], 1e-6).expect("check");
            assert_eq!(got, proved, "radius {r}");
        }
    }

    /// The bound along a line of a net's parameters is never below the distance it bounds, on
    /// bent rational nets and curves, and is rounding only for a curve of the net itself.
    #[test]
    fn the_bound_along_a_net_holds() {
        let mut seed = 7_u64;
        let mut rnd = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as f64 / f64::from(1_u32 << 31)
        };
        let u = [0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0];
        let v = [0.0, 0.0, 0.0, 0.7, 1.0, 1.0, 1.0];
        let mut met = 0;
        for _ in 0..40 {
            let mut points: Vec<[f64; 4]> = Vec::new();
            for i in 0..5 {
                for j in 0..4 {
                    let w = 0.5 + rnd();
                    let p = [
                        10.0 * f64::from(i) + rnd(),
                        9.0 * f64::from(j) + rnd(),
                        5.0 * rnd(),
                    ];
                    points.push([p[0] * w, p[1] * w, p[2] * w, w]);
                }
            }
            let net = Nurbs {
                p: 3,
                q: 2,
                nu: 5,
                nv: 4,
                u: u.to_vec(),
                v: v.to_vec(),
                pw: points.concat(),
            };
            // the net's first border curve (v = 0), and that curve bent off it
            for bent in [0.0, 1.0] {
                let mut pw: Vec<f64> = Vec::new();
                for p in points.iter().step_by(4) {
                    let d = bent * rnd() * p[3];
                    pw.extend_from_slice(&[p[0], p[1] + d, p[2] - d, p[3]]);
                }
                let cn = NurbsCurve {
                    p: 3,
                    n: 5,
                    u: u.to_vec(),
                    pw,
                };
                let (a, b) = (0.4 + 0.3 * rnd(), 0.75 + 0.25 * rnd());
                let turn = bent * 0.2;
                let wa = Point2::new(a + turn * (rnd() - 0.5).max(0.0), turn * rnd());
                let wb = Point2::new(b - turn * rnd(), turn * rnd());
                let bound = hull::along(&cn, &net, a, b, wa, wb).expect("one piece");
                if bent == 0.0 {
                    assert!(bound < 1e-11, "{bound}");
                }
                for i in 0..=32 {
                    let f = f64::from(i) / 32.0;
                    let at = |p: f64, q: f64| Ivl::from(p + f * (q - p));
                    let c = curve_derivs_over(&cn, at(a, b), 0, None).expect("curve")[0];
                    let s = partials_over(&net, at(wa.x, wb.x), at(wa.y, wb.y), 0)
                        .expect("net")
                        .expect("weights")
                        .at(0, 0);
                    let least = norm_down(sub(c, s));
                    // (`f`'s own rounding moves the two points along by a few ulps)
                    assert!(least <= bound + 1e-11, "{least} past {bound}");
                    met += usize::from(least > 0.05 * bound);
                }
            }
        }
        assert!(met > 1000, "{met}");
    }

    /// `bend_low` never exceeds `bend` on nets with constant second partials (a flat
    /// bilinear net, a twisted one, the tilted cylinder's plane under its rational arc), for
    /// parts of a segment `bend` saw, with arbitrary feet; on the flat net it is positive on
    /// most of them.
    #[test]
    fn the_inherited_bound_is_below_bend() {
        let bilinear = |z11: f64| {
            let mut pw = vec![0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 0.0, 1.0, 10.0, 0.0, 0.0, 1.0];
            pw.extend_from_slice(&[10.0, 10.0, z11, 1.0]);
            Nurbs {
                p: 1,
                q: 1,
                nu: 2,
                nv: 2,
                u: vec![0.0, 0.0, 1.0, 1.0],
                v: vec![0.0, 0.0, 2.0, 2.0],
                pw,
            }
        };
        let data: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../solidcore-kernel/tests/data/issue_15282_tilt_cyl_mate_pair.json"
        )))
        .expect("fixture");
        let arc = NurbsCurve::of(match arc(0.0).kind() {
            CurveKind::BSpline(b) => b,
            _ => panic!("arc"),
        })
        .expect("arc");
        let cases: Vec<(NurbsCurve, Nurbs)> = vec![
            (arc.clone(), bilinear(0.0)),
            (arc, bilinear(3.0)),
            (
                fixture_curve(&data["new"]).0,
                fixture_net(&data["s"][1]["net"]).0,
            ),
        ];
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut unit = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for (i, (cn, net)) in cases.into_iter().enumerate() {
            let twist = bilinear_twist(&net).expect("a bilinear net");
            let (t0, t1) = (cn.u[cn.p], cn.u[cn.n]);
            let (u0, u1, v0, v1) = (net.u[net.p], net.u[net.nu], net.v[net.q], net.v[net.nv]);
            let c = Checked { net, offset: None };
            let (mut evaluated, mut positive) = (0, 0);
            for _ in 0..200 {
                let (x, y) = (unit(), unit());
                let a = t0 + (t1 - t0) * x.min(y);
                let b = t0 + (t1 - t0) * x.max(y);
                let mut w = || Point2::new(u0 + (u1 - u0) * unit(), v0 + (v1 - v0) * unit());
                let mut seen = None;
                let _ = bend(&cn, &c, a, b, w(), w(), &mut seen);
                let parent = seen.expect("the curve's enclosure");
                for (p, q) in [(0.0, 0.5), (0.5, 1.0), (0.25, 0.5), (0.4, 0.65)] {
                    let (sa, sb) = (a + (b - a) * p, (a + (b - a) * q).min(b));
                    let Some((_, _, c2)) = bend_over([Some(parent), None], sa, sb) else {
                        panic!("case {i}: a part of the segment");
                    };
                    let (wa, wb) = (w(), w());
                    let low = bend_low(c2, twist, sa, sb, wa, wb);
                    if let Some(e) = bend(&cn, &c, sa, sb, wa, wb, &mut None) {
                        assert!(low <= e, "case {i}: low {low} over bend {e}");
                        evaluated += 1;
                        positive += usize::from(low > 0.0);
                    }
                }
            }
            assert_eq!(evaluated, 800, "case {i}");
            // on the flat net `g'' = C''`: positive wherever the arc's enclosure is
            assert!(i > 0 || positive > 400, "case {i}: {positive}");
        }
        // an interval not holding the segment gives nothing
        assert!(bend_over([Some((0.0, 1.0, 2.0)), None], 0.5, 1.5).is_none());
    }

    /// The curve of `{"p", "u", "pw"}` (homogeneous control points).
    fn fixture_curve(v: &serde_json::Value) -> (NurbsCurve, Curve) {
        let p = v["p"].as_u64().expect("p") as usize;
        let u: Vec<f64> = serde_json::from_value(v["u"].clone()).expect("u");
        let pw: Vec<f64> = serde_json::from_value(v["pw"].clone()).expect("pw");
        let pts: Vec<CPoint> = pw
            .chunks(4)
            .map(|c| CPoint::new(c[0], c[1], c[2], c[3]))
            .collect();
        let bs =
            BSplineCurve::from_data(3, pts.len() - 1, u.len() - 1, p, &pts, &u).expect("curve");
        (NurbsCurve::of(&bs).expect("nurbs"), Curve::from(bs))
    }

    /// The net of `{"p", "q", "nu", "nv", "u", "v", "pw"}` (u-major homogeneous points).
    fn fixture_net(v: &serde_json::Value) -> (Nurbs, Surface) {
        let n = |k: &str| v[k].as_u64().expect(k) as usize;
        let (p, q, nu, nv) = (n("p"), n("q"), n("nu"), n("nv"));
        let u: Vec<f64> = serde_json::from_value(v["u"].clone()).expect("u");
        let w: Vec<f64> = serde_json::from_value(v["v"].clone()).expect("v");
        let pw: Vec<f64> = serde_json::from_value(v["pw"].clone()).expect("pw");
        let rows: Vec<Vec<CPoint>> = (0..nu)
            .map(|i| {
                (0..nv)
                    .map(|j| {
                        let c = &pw[(i * nv + j) * 4..(i * nv + j) * 4 + 4];
                        CPoint::new(c[0], c[1], c[2], c[3])
                    })
                    .collect()
            })
            .collect();
        let bs = BSplineSurface::from_data(
            nu - 1,
            nv - 1,
            p,
            q,
            u.len() - 1,
            w.len() - 1,
            &rows,
            &u,
            &w,
        )
        .expect("net");
        (Nurbs::of(&bs).expect("nurbs"), Surface::from(bs))
    }

    /// A certified lower bound of the distance from the box `x` to the net over its whole
    /// knot domain: branch and bound over parameter boxes, each box's points enclosed
    /// ([`partials_over`]) and its distance bounded below ([`norm_down`]), a box cut in
    /// two along its longer side until its bound reaches `target` or 40 cuts.
    fn net_distance_lower_bound(net: &Nurbs, x: IV3, target: f64) -> f64 {
        let (u0, u1) = (net.u[net.p], net.u[net.nu]);
        let (v0, v1) = (net.v[net.q], net.v[net.nv]);
        let mut stack = vec![(Ivl::new(u0, u1), Ivl::new(v0, v1), 0u32)];
        let mut lb = f64::INFINITY;
        while let Some((u, v, depth)) = stack.pop() {
            let s = partials_over(net, u, v, 0)
                .expect("box")
                .expect("weights")
                .at(0, 0);
            let d = norm_down(sub(x, s));
            if d >= target || depth >= 40 {
                lb = lb.min(d);
                continue;
            }
            if u.hi - u.lo >= v.hi - v.lo {
                let m = 0.5 * (u.lo + u.hi);
                stack.push((Ivl::new(u.lo, m), v, depth + 1));
                stack.push((Ivl::new(m, u.hi), v, depth + 1));
            } else {
                let m = 0.5 * (v.lo + v.hi);
                stack.push((u, Ivl::new(v.lo, m), depth + 1));
                stack.push((u, Ivl::new(m, v.hi), depth + 1));
            }
        }
        lb
    }

    /// `pe_Fillet_tilt_cyl_on_box_f1_d0_out_ext` (goldens), the mated pair whose ends
    /// match: the old offset edge, the intersection and the two extended surfaces (a
    /// rational quadratic by linear net, the tilted cylinder's side, and a bilinear net),
    /// dumped once from the mate. The old edge's point at t = 126.32/34 is certified at
    /// least 0.3 from the bilinear net, 220 times its tolerance 1.34e-3: the old edge is not
    /// a mate of the two faces. The intersection is proved within the tolerance of both.
    #[test]
    fn tilt_cyl_old_offset_edge_is_off_its_plane_and_the_intersection_is_on_both() {
        let data: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../solidcore-kernel/tests/data/issue_15282_tilt_cyl_mate_pair.json"
        )))
        .expect("fixture");
        let tol = data["tol"].as_f64().expect("tol");
        let (old, _) = fixture_curve(&data["old"]);
        let (_, s1) = fixture_net(&data["s"][0]["net"]);
        let (net2, s2) = fixture_net(&data["s"][1]["net"]);
        let t = data["ivl"][1].as_f64().expect("ivl") / 34.0;
        let x = curve_derivs_over(&old, Ivl::from(t), 0, None).expect("point")[0];
        let lb = net_distance_lower_bound(&net2, x, 0.3);
        assert!(lb >= 0.3, "lower bound {lb}");
        assert!(lb > tol);
        let (_, new) = fixture_curve(&data["new"]);
        let ivl = Extent1d::from_min_max(
            data["new_ivl"][0].as_f64().expect("ivl"),
            data["new_ivl"][1].as_f64().expect("ivl"),
        );
        let k = Kernel::default();
        assert!(curve_on_surfaces(&k, &new, ivl, [&s1, &s2], tol).expect("check"));
    }

    mod analytic_kinds {
        use super::super::*;
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        use crate::curve::line::Line;
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::geom::vector2d::Vec2;
        use crate::math::det;
        use crate::math::Vec3;
        use crate::surface::cone::Cone;
        use crate::surface::plane::Plane;

        const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
        const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
        const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

        /// The plane through `o` spanned by `x` and `y`, unit scales, over `[-100, 100]^2`.
        fn plane(o: Point3, x: Vec3, y: Vec3) -> Surface {
            let dom = Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0);
            Surface::from(Plane::new(o, x, y, Vec2::new(1.0, 1.0), &dom))
        }

        fn line(a: Point3, b: Point3) -> (Curve, Extent1d) {
            let c = Curve::from(Line::create_line_segment(3, a, b, None).expect("line"));
            let ivl = c.natural_interval();
            (c, ivl)
        }

        fn circle(k: &Kernel, center: Point3, r: f64) -> (Curve, Extent1d) {
            let e = Ellipse::new_circle(
                k,
                center,
                X,
                Y,
                Extent1d::from_min_max(0.0, 360.0),
                r,
                &EllipseOptions::default(),
            )
            .expect("circle");
            let c = Curve::from(e);
            let ivl = c.natural_interval();
            (c, ivl)
        }

        /// The cone about the z axis of radius `r` at z = 0 and semi-angle `deg`.
        fn cone(k: &Kernel, r: f64, deg: f64) -> Surface {
            Surface::from(
                Cone::new_unbounded(k, Point3::ZERO, X, Y, r, deg, false, false).expect("cone"),
            )
        }

        #[test]
        fn a_line_in_two_planes_is_proved_and_one_off_them_is_not() {
            let k = Kernel::default();
            let (a, b) = (
                plane(Point3::ZERO, X, Y),
                plane(Point3::new(5.0, 0.0, 0.0), Y, Z),
            );
            let (l, ivl) = line(Point3::new(5.0, 0.0, 0.0), Point3::new(5.0, 10.0, 0.0));
            assert!(curve_on_surfaces(&k, &l, ivl, [&a, &b], 1e-9).expect("check"));
            let (l, ivl) = line(Point3::new(5.0, 0.0, 1e-3), Point3::new(5.0, 10.0, 1e-3));
            assert!(!curve_on_surfaces(&k, &l, ivl, [&a, &b], 1e-6).expect("check"));
            assert!(curve_on_surfaces(&k, &l, ivl, [&a, &b], 2e-3).expect("check"));
        }

        /// `gen0732` (goldens, `offset.offset_geometry_creation`): the mated pair whose ends
        /// match, a line from (0, 0, 10) to (2, 0, 10) on the planes y = 0 and z = 10 over
        /// `[0, 10]^2`, its ends on both planes' domain edges (x = 0, and the plane
        /// coordinate 10 or 0 across). It is proved on both at its tolerance 1e-5, the
        /// rounding of its ends past the domain edges counted as the clamped point's move,
        /// so `MateEdges` keeps it as upstream does and the row does not move.
        #[test]
        fn gen0732s_line_on_two_bounded_planes_is_proved() {
            let k = Kernel::default();
            let dom = Extent2d::from_bounds(0.0, 0.0, 10.0, 10.0);
            let side = Surface::from(Plane::new(Point3::ZERO, X, Z, Vec2::new(1.0, 1.0), &dom));
            let top = Surface::from(Plane::new(
                Point3::new(0.0, 0.0, 10.0),
                X,
                Y,
                Vec2::new(1.0, 1.0),
                &dom,
            ));
            let (l, ivl) = line(Point3::new(0.0, 0.0, 10.0), Point3::new(2.0, 0.0, 10.0));
            assert!(curve_on_surfaces(&k, &l, ivl, [&side, &top], 1e-5).expect("check"));
        }

        /// A foot outside a bounded plane's domain is not proved.
        #[test]
        fn a_line_beyond_a_bounded_plane_is_not_proved() {
            let k = Kernel::default();
            let a = plane(Point3::ZERO, X, Y);
            let (l, ivl) = line(Point3::new(50.0, 0.0, 0.0), Point3::new(150.0, 0.0, 0.0));
            assert!(!curve_on_surfaces(&k, &l, ivl, [&a, &a], 1e-6).expect("check"));
        }

        /// The rim where a hole's or a cone's wall meets the flat face round it takes few segments
        /// to prove on both, at the origin and 10 m out, square to the world or leaning; and
        /// the distance is held: a circle 0.9 of it too large is proved there, one 1.1 of it is not.
        /// Boxed in world coordinates a leaning circle ran out of segments even at the
        /// origin, and one far out took more the farther it stood.
        #[test]
        fn a_rim_takes_few_segments_wherever_it_stands_and_leans() {
            let k = Kernel::default();
            let tol = 1e-5;
            // an orthonormal pair to rounding: (2, -2, 1) / 3 and (1, 2, 2) / 3
            let third = 1.0 / 3.0;
            let leaning = (
                Vec3::new(2.0 * third, -2.0 * third, third),
                Vec3::new(third, 2.0 * third, 2.0 * third),
            );
            for (x, y) in [(X, Y), leaning] {
                for far in [0.0, 300.0, 1000.0, 10_000.0] {
                    for deg in [0.0, 10.0, -20.0] {
                        let at = Point3::new(far, -far, 0.3 * far);
                        let wall = Surface::from(
                            Cone::new_unbounded(&k, at, x, y, 8.0, deg, false, false)
                                .expect("cone"),
                        );
                        let ring = plane(at, x, y);
                        let on = |r: f64, s: &Surface| {
                            let turn = Extent1d::from_min_max(0.0, 360.0);
                            let e = EllipseOptions::default();
                            let c = Curve::from(
                                Ellipse::new_circle(&k, at, x, y, turn, r, &e).expect("circle"),
                            );
                            let path = CheckedPath::of(&c, c.natural_interval()).expect("path");
                            let mut budget = MAX_SEGMENTS;
                            let (proved, _) = path
                                .on(&k, s, tol, Solve::Seeded, &mut budget)
                                .expect("check");
                            (proved, MAX_SEGMENTS - budget)
                        };
                        let row = format!("{x:?} {far} out, {deg} degrees");
                        for s in [&wall, &ring] {
                            let (proved, used) = on(8.0, s);
                            assert!(proved && used <= 2048, "{row}: {proved} in {used}");
                        }
                        assert!(on(8.0 + 0.9 * tol, &wall).0, "{row}");
                        assert!(!on(8.0 + 1.1 * tol, &wall).0, "{row}");
                    }
                }
            }
        }

        /// A long straight edge just inside the border of a flat face is proved on it however
        /// the face leans, in few segments, and a ruling is proved on a leaning cylinder
        /// (solidcraft#41894). The faces reach 0.004 past the edge, as the walls the offset
        /// builds at open edges do. The leans are the issue's; at 45 degrees the check in world
        /// coordinates ran out of segments past 262.8. The distance is held: a line 0.9 of
        /// it off the face, or past its border, is proved, one 1.1 of it is not.
        #[test]
        fn a_long_line_beside_a_border_is_proved_however_its_face_leans() {
            let k = Kernel::default();
            let (tol, gap) = (1e-5, 0.004);
            let turned = |axis: Vec3, deg: f64, v: Vec3| {
                let a = axis * (1.0 / axis.length());
                let (s, c) = (det::sin(deg.to_radians()), det::cos(deg.to_radians()));
                v * c + a.cross(v) * s + a * (a.dot(v) * (1.0 - c))
            };
            for (axis, deg) in [
                (X, 0.0),
                (X, 45.0),
                (X, 30.0),
                (Y, 20.0),
                (Vec3::new(1.0, 2.0, 3.0), 37.0),
                (X, 5.0),
            ] {
                // the face stands on the sketch's x axis and runs along its normal
                let [x, n, y] = [X, Y, Z].map(|v| turned(axis, deg, v));
                for (at, long) in [(0.0, 250.0), (0.0, 3000.0), (5000.0, 3000.0)] {
                    let o = Point3::new(at, -at, 0.3 * at);
                    let dom = Extent2d::from_bounds(-gap, -gap, 100.0 + gap, long + gap);
                    let face = Surface::from(Plane::new(o, x, y, Vec2::new(1.0, 1.0), &dom));
                    let drum = Surface::from(
                        Cone::new_unbounded(&k, o, x, n, 8.0, 0.0, false, false).expect("cone"),
                    );
                    let on = |s: &Surface, across: f64, off: f64| {
                        let foot = o + x * across + n * off;
                        let (l, ivl) = line(foot, foot + y * long);
                        let path = CheckedPath::of(&l, ivl).expect("path");
                        let mut budget = MAX_SEGMENTS;
                        let (proved, _) = path
                            .on(&k, s, tol, Solve::Seeded, &mut budget)
                            .expect("check");
                        (proved, MAX_SEGMENTS - budget)
                    };
                    let row = format!("{deg} degrees about {axis:?}, {at} out, {long} long");
                    for across in [0.0, 100.0] {
                        let (proved, used) = on(&face, across, 0.0);
                        assert!(proved && used <= 64, "{row}: {proved} in {used}");
                    }
                    assert!(on(&drum, 8.0, 0.0).0, "{row}");
                    let border = 100.0 + gap;
                    assert!(on(&face, 100.0, 0.9 * tol).0, "{row}");
                    assert!(!on(&face, 100.0, 1.1 * tol).0, "{row}");
                    assert!(on(&face, border + 0.9 * tol, 0.0).0, "{row}");
                    assert!(!on(&face, border + 1.1 * tol, 0.0).0, "{row}");
                    assert!(on(&drum, 8.0 + 0.9 * tol, 0.0).0, "{row}");
                    assert!(!on(&drum, 8.0 + 1.1 * tol, 0.0).0, "{row}");
                }
            }
        }

        /// A cross-section circle and a ruling of a cylinder are proved on it; a circle of
        /// radius 1e-3 more is not.
        #[test]
        fn a_cylinders_circle_and_ruling_are_proved_on_it() {
            let k = Kernel::default();
            let cyl = cone(&k, 5.0, 0.0);
            let top = plane(Point3::new(0.0, 0.0, 2.0), X, Y);
            let (c, ivl) = circle(&k, Point3::new(0.0, 0.0, 2.0), 5.0);
            assert!(curve_on_surfaces(&k, &c, ivl, [&cyl, &top], 1e-9).expect("check"));
            let (c, ivl) = circle(&k, Point3::new(0.0, 0.0, 2.0), 5.001);
            assert!(!curve_on_surfaces(&k, &c, ivl, [&cyl, &top], 1e-6).expect("check"));
            let side = plane(Point3::ZERO, X, Z);
            let (l, ivl) = line(Point3::new(5.0, 0.0, -3.0), Point3::new(5.0, 0.0, 7.0));
            assert!(curve_on_surfaces(&k, &l, ivl, [&cyl, &side], 1e-9).expect("check"));
        }

        /// The cylinder of radius 5 about the z axis, its frame's axes stored as given.
        fn cylinder_on_frame(k: &Kernel, x: Vec3, y: Vec3) -> Surface {
            let mut c =
                Cone::new_unbounded(k, Point3::ZERO, X, Y, 5.0, 0.0, false, false).expect("cone");
            c.rev.position = Axis2Placement::from_stored(Point3::ZERO, x, y);
            Surface::from(c)
        }

        /// solidcraft#36774: a cylinder whose frame is off orthonormal by the rounding of the
        /// points it was read from (5 to 1000 ulps) has its circle proved on it as one with an
        /// exact frame has, and a circle of radius 1e-3 more is still not proved. A limit of 4
        /// ulps proved nothing on such a cylinder.
        #[test]
        fn a_cylinders_circle_is_proved_whatever_the_rounding_of_its_frame() {
            let k = Kernel::default();
            for ulps in [0.0, 3.0, 5.0, 16.0, 1000.0] {
                let cyl = cylinder_on_frame(&k, X, Vec3::new(ulps * f64::EPSILON, 1.0, 0.0));
                let (c, ivl) = circle(&k, Point3::new(0.0, 0.0, 2.0), 5.0);
                assert!(
                    curve_on_surfaces(&k, &c, ivl, [&cyl, &cyl], 1e-9).expect("check"),
                    "{ulps} ulps"
                );
                let (c, ivl) = circle(&k, Point3::new(0.0, 0.0, 2.0), 5.001);
                assert!(
                    !curve_on_surfaces(&k, &c, ivl, [&cyl, &cyl], 1e-6).expect("check"),
                    "{ulps} ulps"
                );
            }
        }

        /// A frame skewed by `s = 1e-4` (`X . Y = s`) makes the surface an ellipse in section:
        /// `|cos u X + sin u Y|^2 = 1 + s sin 2u`, so at `u = 45` degrees it lies about
        /// `5 s / 2 = 2.5e-4` off the circle of radius 5. The allowance counts that: the circle
        /// is not proved within 1e-4, and is within 1e-1. A frame off by more than the
        /// allowance's derivation holds for (1e-3) proves nothing at any distance.
        #[test]
        fn a_skewed_cylinder_frame_is_counted_and_refused_past_the_derivations_limit() {
            let k = Kernel::default();
            let (c, ivl) = circle(&k, Point3::new(0.0, 0.0, 2.0), 5.0);
            let cyl = cylinder_on_frame(&k, X, Vec3::new(1e-4, 1.0, 0.0));
            assert!(!curve_on_surfaces(&k, &c, ivl, [&cyl, &cyl], 1e-4).expect("check"));
            assert!(curve_on_surfaces(&k, &c, ivl, [&cyl, &cyl], 1e-1).expect("check"));
            let cyl = cylinder_on_frame(&k, X, Vec3::new(2e-3, 1.0, 0.0));
            assert!(!curve_on_surfaces(&k, &c, ivl, [&cyl, &cyl], 1.0).expect("check"));
        }

        /// A cone of slope `T = 1e6` over heights `[0, 1]`, its frame's `X` and `Y` 1.0001 long:
        /// every point of it is at least `1.0001 (1e6 + 1) = 1000101` from the axis. A line of
        /// length 0.2 at height -1, 1 to 1.005 from the axis, is within 0.005 of the cone
        /// continued there and at least 1000099 from the cone itself, so it is not proved within
        /// 1000050. An allowance for the clamped height that took `X` and `Y` as unit long
        /// gave 1000001 and proved it.
        #[test]
        fn a_line_below_a_stretched_cone_counts_the_stretch() {
            let k = Kernel::default();
            let r0 = 1e6 + 1.0;
            let mut c = Cone::new_bounded(
                Point3::ZERO,
                X,
                Y,
                r0,
                r0 + 1e6,
                0.0,
                360.0,
                1.0,
                false,
                false,
                false,
            );
            c.rev.position = Axis2Placement::from_stored(
                Point3::ZERO,
                Vec3::new(1.0001, 0.0, 0.0),
                Vec3::new(0.0, 1.0001, 0.0),
            );
            let cone = Surface::from(c);
            let (l, ivl) = line(Point3::new(1.0, -0.1, -1.0), Point3::new(1.0, 0.1, -1.0));
            assert!(!curve_on_surfaces(&k, &l, ivl, [&cone, &cone], 1_000_050.0).expect("check"));
            assert!(curve_on_surfaces(&k, &l, ivl, [&cone, &cone], 1_000_300.0).expect("check"));
        }

        /// The circle at height 4 of a cone of semi-angle 30 degrees has radius
        /// `2 + 4 tan 30`.
        #[test]
        fn a_cones_circle_is_proved_on_it() {
            let k = Kernel::default();
            let c30 = cone(&k, 2.0, 30.0);
            let top = plane(Point3::new(0.0, 0.0, 4.0), X, Y);
            let r = 2.0 + 4.0 * det::tan((30.0f64).to_radians());
            let (c, ivl) = circle(&k, Point3::new(0.0, 0.0, 4.0), r);
            assert!(curve_on_surfaces(&k, &c, ivl, [&c30, &top], 1e-9).expect("check"));
            let (c, ivl) = circle(&k, Point3::new(0.0, 0.0, 4.0), r + 1e-3);
            assert!(!curve_on_surfaces(&k, &c, ivl, [&c30, &top], 1e-6).expect("check"));
        }

        /// A circle about a cylinder's axis is not proved: the axis is where the distance
        /// is not smooth.
        #[test]
        fn a_curve_through_a_cylinders_axis_is_not_proved() {
            let k = Kernel::default();
            let cyl = cone(&k, 5.0, 0.0);
            let (l, ivl) = line(Point3::new(-5.0, 0.0, 0.0), Point3::new(5.0, 0.0, 0.0));
            assert!(!curve_on_surfaces(&k, &l, ivl, [&cyl, &cyl], 1.0).expect("check"));
        }

        /// A plane holding a number that is not one proves nothing.
        #[test]
        fn a_plane_that_is_not_a_number_proves_nothing() {
            let k = Kernel::default();
            let a = plane(Point3::new(f64::NAN, 0.0, 0.0), X, Y);
            let (l, ivl) = line(Point3::new(5.0, 0.0, 0.0), Point3::new(5.0, 10.0, 0.0));
            assert!(!curve_on_surfaces(&k, &l, ivl, [&a, &a], 1.0).expect("check"));
        }
    }

    /// An offset of a net is checked through its normal: the arc in z = 0.5 lies on the
    /// plane offset by 0.5, not on it offset by 0.501.
    #[test]
    fn an_offset_surface_is_checked_through_its_normal() {
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let off =
            |d: f64| Surface::from(OffsetSurface::new(&k, d, plane(0.0), true, 0).expect("offset"));
        let (a, b) = (off(0.5), off(0.501));
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        assert!(curve_on_surfaces(&k, &arc(0.5), ivl, [&a, &a], 1e-6).expect("check"));
        assert!(!curve_on_surfaces(&k, &arc(0.5), ivl, [&a, &b], 1e-6).expect("check"));
    }

    /// A biquadratic bump over `[0, 1]^2` and its iso-curve u = 1/2, a quadratic B-spline
    /// lying on it exactly (control points the rows' 1/4, 1/2, 1/4 blend).
    fn bump_and_iso() -> (Surface, Curve) {
        let z = [[0.0, 0.3, 0.0], [0.4, 1.0, 0.2], [0.0, 0.5, 0.1]];
        let p = |i: usize, j: usize| {
            [
                i as f64 * 5.0,
                j as f64 * 4.0,
                z.get(i).and_then(|r| r.get(j)).copied().unwrap_or(0.0) * 3.0,
            ]
        };
        let pw: Vec<Vec<CPoint>> = (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| {
                        let q = p(i, j);
                        CPoint::new(q[0], q[1], q[2], 1.0)
                    })
                    .collect()
            })
            .collect();
        let knots = [0., 0., 0., 1., 1., 1.];
        let s = Surface::from(
            BSplineSurface::from_data(2, 2, 2, 2, 5, 5, &pw, &knots, &knots).expect("bump"),
        );
        let iso: Vec<CPoint> = (0..3)
            .map(|j| {
                let (a, b, c) = (p(0, j), p(1, j), p(2, j));
                let m = |k: usize| 0.25 * a[k] + 0.5 * b[k] + 0.25 * c[k];
                CPoint::new(m(0), m(1), m(2), 1.0)
            })
            .collect();
        let c = Curve::from(BSplineCurve::from_data(3, 2, 5, 2, &iso, &knots).expect("iso"));
        (s, c)
    }

    /// On a curved net the check runs through its second partials (`bend`'s S'' term), and
    /// on an offset of it through the normal's second derivative: the iso-curve is on the
    /// net, and 1e-4 off its offset by 1e-4.
    #[test]
    fn a_curve_on_a_curved_net_and_near_its_offset_is_checked() {
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let (s, c) = bump_and_iso();
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        assert!(curve_on_surfaces(&k, &c, ivl, [&s, &s], 1e-6).expect("check"));
        let off = Surface::from(OffsetSurface::new(&k, 1e-4, s.clone(), true, 0).expect("offset"));
        assert!(curve_on_surfaces(&k, &c, ivl, [&s, &off], 1e-3).expect("check"));
        assert!(!curve_on_surfaces(&k, &c, ivl, [&s, &off], 1e-5).expect("check"));
    }

    /// Seeded feet (a local solve from the nearest foot found) prove what the global feet
    /// prove, on the net and on its offset, and are used there; off the offset by more than
    /// the distance neither proves it.
    #[test]
    fn seeded_feet_prove_what_global_feet_prove() {
        use crate::surface::offset_surface::OffsetSurface;
        let k = Kernel::default();
        let (s, c) = bump_and_iso();
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let off = Surface::from(OffsetSurface::new(&k, 1e-4, s.clone(), true, 0).expect("offset"));
        for (other, tol, on) in [(&s, 1e-6, true), (&off, 1e-3, true), (&off, 1e-5, false)] {
            let mut results = Vec::new();
            for solve in [Solve::Global, Solve::Seeded] {
                let mut seeded = false;
                let r = check(&k, &c, ivl, [&s, other], tol, solve, &mut seeded).expect("check");
                assert_eq!(seeded, solve == Solve::Seeded, "{tol:e}");
                results.push(r);
            }
            assert_eq!(results, [on, on], "{tol:e}");
        }
    }

    /// A net carrying a procedural definition is evaluated exactly, not through its net,
    /// so nothing is proved on it (nor on an offset of it): an edge on it falls back to the
    /// installed intersection. The same net bare is proved.
    #[test]
    fn nothing_is_proved_on_a_procedural_surface() {
        use crate::surface::offset_surface::OffsetSurface;
        use crate::surface::procedural_sweep::ProceduralSweep;
        let k = Kernel::default();
        let line = |a: [f64; 3], b: [f64; 3]| {
            let pw = [
                CPoint::new(a[0], a[1], a[2], 1.0),
                CPoint::new(b[0], b[1], b[2], 1.0),
            ];
            BSplineCurve::from_data(3, 1, 3, 1, &pw, &[0.0, 0.0, 1.0, 1.0]).expect("line")
        };
        let profile = line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        let path = line([0.0, 0.0, 0.0], [0.0, 0.0, 5.0]);
        let (sweep, _) = ProceduralSweep::create_path_exact(
            &profile,
            &path,
            crate::math::Vec3::new(1.0, 0.0, 0.0),
        )
        .expect("sweep");
        // the guard reads only whether a definition is kept, so the plane's net carries
        // the sweep's here: the arc is proved on the bare net and not on the marked one
        let bare = plane(0.0);
        let edge = arc(0.0);
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        assert!(curve_on_surfaces(&k, &edge, ivl, [&bare, &bare], 1e-6).expect("check"));
        let mut swept = bare.clone();
        swept.set_sweep_definition(sweep);
        assert!(Checked::of(&k, &swept).is_none());
        assert!(!curve_on_surfaces(&k, &edge, ivl, [&bare, &swept], 1e-6).expect("check"));
        let off = Surface::from(OffsetSurface::new(&k, 0.5, swept, true, 0).expect("offset"));
        assert!(Checked::of(&k, &off).is_none());
    }

    /// `Feet::foot` passes its calls through `ignored`: an ordinary failure (a parameter that is
    /// not a number) is an unproved segment, `Ok(None)`, while a cancellation is passed on.
    /// The closest-point solve on these nets does not poll the token itself, so the check's
    /// own per-segment poll is what returns `Cancelled` here.
    #[test]
    fn a_failed_foot_is_unproved_and_a_cancelled_check_is_passed_on() {
        let (s, c) = (plane(0.0), arc(0.0));
        let k = Kernel::default();
        let mut feet = Feet::new(Solve::Global, 1e-6);
        assert!(feet.foot(&k, &s, 0.5, &c, None).expect("foot").is_some());
        assert_eq!(feet.foot(&k, &s, f64::NAN, &c, None).expect("foot"), None);
        let mut k = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        k.set_cancel_token(token.clone());
        token.cancel();
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let r = curve_on_surfaces(&k, &c, ivl, [&s, &s], 1e-6);
        assert!(
            matches!(r, Err(crate::error::SolidError::Cancelled { .. })),
            "{r:?}"
        );
    }
}
