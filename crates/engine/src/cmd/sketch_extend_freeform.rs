//! Sketch Extend on an open spline: the end nearest the click grows along the spline's own end
//! span, the same polynomial carried on past the end, out to the first curve in its way. The
//! spline stays one spline and is unchanged up to its old end: the end span's start is inserted
//! as a knot until the span stands alone (Boehm's insertion, which does not move the curve), and
//! the span's Bézier is then re-expressed over the longer parameter range (de Casteljau at the
//! new end, which is exact for any parameter). A fit point spline is first made the control point
//! spline it is, exactly, as a fillet does. A free end grows in place; an end or end-span point
//! that something else holds stays, and the extension is a new spline from that end instead.
//!
//! A conic grows the same way along the conic itself ([`extend_conic`]): its rational quadratic
//! carried on past the end, exactly.

use solidcraft_geom::bspline::{self, HPoint};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Seg2, Vec2, Vec3};
use solidcraft_sketch::{CurveKind, Nurbs, Sketch};

use crate::Result;
use crate::params::bad;

/// How far past its end a spline's extension looks for a curve to stop it, in lengths of the end
/// span's parameter: a cubic carried on much further than that curls away from where the spline
/// was heading.
const REACH: f64 = 3.0;

/// The point nearer `at` of open spline `ci`'s two ends, as `Some(true)` for its last one. None
/// when `ci` is not an open spline.
pub fn spline_end_at(sk: &Sketch, ci: usize, at: Vec2) -> Option<bool> {
    let curve = sk.curves.get(ci)?;
    // A piece of a projected spline doesn't extend: its ends drag along that curve.
    if !matches!(curve.kind, CurveKind::Spline { periodic: false, .. }) || sk.cut_spline_source(ci).is_some() {
        return None;
    }
    let (a, b) = curve.kind.ends()?;
    let (qa, qb) = (sk.point(a)?, sk.point(b)?);
    (qa.dist(qb) > 1e-9).then(|| at.dist(qb) <= at.dist(qa))
}

/// A spline in control point form, its end span standing alone: control points (with the sketch
/// point each one still is, if any), knots, degree.
struct Isolated {
    ctrl: Vec<Vec2>,
    ids: Vec<Option<usize>>,
    knots: Vec<f64>,
    degree: usize,
}

/// Spline `ci` as control points and knots with its last span (`at_end`) or first span standing
/// alone. A fit point spline is read as the control point spline it is ([`as_control_form`]).
fn isolated(sk: &Sketch, ci: usize, at_end: bool, cmd: &str) -> Result<Isolated> {
    let id = sk.curves.get(ci).map(|c| c.id.clone()).unwrap_or_default();
    let failed = || bad(cmd, format!("`{id}` could not be extended"));
    let (pts, degree, knots, rational) = match sk.curves.get(ci).map(|c| c.kind.clone()) {
        Some(CurveKind::Spline { pts, control: true, periodic: false, degree, nurbs, handles }) => {
            if !handles.is_empty() {
                return Err(bad(cmd, format!("`{id}` has tangent handles: reset them first (sketch.spline.reset_handles)")));
            }
            let d = usize::from(degree).min(pts.len().saturating_sub(1)).max(1);
            let knots = match &nurbs {
                Some(n) => n.knots.clone(),
                None => {
                    let spans = pts.len() - d;
                    let mut k = vec![0.0; d + 1];
                    k.extend((1..spans).map(|i| i as f64 / spans as f64));
                    k.extend(std::iter::repeat_n(1.0, d + 1));
                    k
                }
            };
            let rational = nurbs.as_ref().is_some_and(|n| n.weights.iter().any(|w| *w != 1.0));
            (pts.iter().map(|p| Some(*p)).collect::<Vec<_>>(), d, knots, rational)
        }
        Some(CurveKind::Spline { control: false, periodic: false, handles, pts, .. }) => {
            if !handles.is_empty() {
                return Err(bad(cmd, format!("`{id}` has tangent handles: reset them first (sketch.spline.reset_handles)")));
            }
            let segs = sk.exact_segs(ci).ok_or_else(failed)?;
            if segs.is_empty() || segs.len() + 1 != pts.len() {
                return Err(bad(
                    cmd,
                    format!("not supported yet: extending `{id}`, a fit point spline whose spans do not run from fit point to fit point"),
                ));
            }
            // Its cubic spans, joined at knots of full multiplicity: the fit points are the joints.
            let mut ids = vec![pts.first().copied()];
            for (k, seg) in segs.iter().enumerate() {
                let Seg2::Cubic { .. } = seg else { return Err(failed()) };
                ids.extend([None, None, pts.get(k + 1).copied()]);
            }
            let n = segs.len();
            let mut knots = vec![0.0; 4];
            for k in 1..n {
                knots.extend([k as f64; 3]);
            }
            knots.extend([n as f64; 4]);
            (ids, 3, knots, false)
        }
        _ => return Err(bad(cmd, "only lines, arcs, conics and open splines can be extended")),
    };
    if rational {
        return Err(bad(cmd, format!("not supported yet: extending `{id}`, a rational spline")));
    }
    // The control points' positions: the fit point spline's from its exact spans.
    let ctrl: Vec<Vec2> = match sk.curves.get(ci).map(|c| &c.kind) {
        Some(CurveKind::Spline { control: false, .. }) => {
            let segs = sk.exact_segs(ci).ok_or_else(failed)?;
            let mut out = Vec::with_capacity(3 * segs.len() + 1);
            for (k, seg) in segs.iter().enumerate() {
                let Seg2::Cubic { p0, p1, p2, p3 } = *seg else { return Err(failed()) };
                if k == 0 {
                    out.push(p0);
                }
                out.extend([p1, p2, p3]);
            }
            out
        }
        _ => pts.iter().map(|p| p.and_then(|p| sk.point(p))).collect::<Option<_>>().ok_or_else(failed)?,
    };
    if ctrl.len() != pts.len() || knots.len() != ctrl.len() + degree + 1 {
        return Err(failed());
    }
    // The end span's inner knot, inserted until it repeats `degree` times: the span then has its
    // own `degree + 1` control points, its Bézier.
    let last = ctrl.len() - 1;
    let inner = if at_end { knots.iter().rev().copied().find(|k| *k < knots[last + 1]) } else { knots.iter().copied().find(|k| *k > knots[degree]) };
    let Some(s) = inner.filter(|s| *s > knots[degree] && *s < knots[last + 1]) else { return Ok(Isolated { ctrl, ids: pts, knots, degree }) };
    let mut h: Vec<HPoint> = ctrl.iter().map(|p| HPoint::weighted(Vec3::new(p.x, p.y, 0.0), 1.0)).collect();
    let mut ids = pts;
    let mut k = knots;
    for _ in 0..degree {
        if k.iter().filter(|x| **x == s).count() >= degree {
            break;
        }
        let span = bspline::find_span(&k, degree, h.len(), s).ok_or_else(failed)?;
        let kn = |j: usize| k.get(j).copied().unwrap_or(0.0);
        // As `bspline::insert_knot` places them: the points it leaves keep their sketch point.
        let moved: Vec<Option<usize>> = (0..=ids.len())
            .map(|j| {
                if j + degree <= span {
                    ids.get(j).copied().flatten()
                } else if j > span {
                    ids.get(j - 1).copied().flatten()
                } else if kn(j + degree) > kn(j) {
                    None
                } else {
                    ids.get(j).copied().flatten()
                }
            })
            .collect();
        (k, h) = bspline::insert_knot(degree, &k, &h, s).map_err(|e| bad(cmd, format!("`{id}`: {e}")))?;
        ids = moved;
    }
    let ctrl = h.iter().map(|p| p.project().map(|v| Vec2::new(v.x, v.y)).filter(|v| v.is_finite())).collect::<Option<Vec<_>>>().ok_or_else(failed)?;
    Ok(Isolated { ctrl, ids, knots: k, degree })
}

/// The Bézier `b` (on 0..1) carried on to `t` (> 1), as the Bézier of the same polynomial on
/// 0..t: the left points of de Casteljau's construction at `t`.
fn carried(b: &[Vec2], t: f64) -> Vec<Vec2> {
    let mut row = b.to_vec();
    let mut out = vec![row[0]];
    while row.len() > 1 {
        row = row.windows(2).map(|w| w[0].lerp(w[1], t)).collect();
        out.push(row[0]);
    }
    out
}

/// The exact piece of the polynomial of Bézier `b` from parameter 1 to `t`.
fn piece(b: &[Vec2], t: f64) -> Option<Seg2> {
    let whole = carried(b, t);
    let n = whole.len().checked_sub(1)?;
    let seg = match whole[..] {
        [p0, p1, p2, p3] => Seg2::Cubic { p0, p1, p2, p3 },
        _ if (1..=solidcraft_kernel::api::record::MAX_BEZIER_DEGREE).contains(&n) => {
            let mut p = [Vec2::ZERO; solidcraft_kernel::api::record::MAX_BEZIER_DEGREE + 1];
            p[..=n].copy_from_slice(&whole);
            Seg2::Bezier { n: n as u8, p }
        }
        _ => return None,
    };
    Some(seg.split_at(1.0 / t).1)
}

/// Where spline `ci` grows from its end nearest `at`: that end (`at_end` for its last), the
/// spline with that end span standing alone, the span's Bézier running out of the spline at its 1
/// end, the parameter `t` the span is carried on to, and the point there with the curve that
/// stops it.
struct Aim {
    at_end: bool,
    iso: Isolated,
    bez: Vec<Vec2>,
    t: f64,
    q: Vec2,
    cutter: usize,
}

fn aim(sk: &Sketch, ci: usize, at: Vec2, cmd: &str) -> Result<Aim> {
    let id = sk.curves.get(ci).map(|c| c.id.clone()).unwrap_or_default();
    let at_end = spline_end_at(sk, ci, at).ok_or_else(|| bad(cmd, format!("`{id}` is closed: it has no end to extend")))?;
    let iso = isolated(sk, ci, at_end, cmd)?;
    let (d, n) = (iso.degree, iso.ctrl.len());
    let bez: Vec<Vec2> = if at_end {
        iso.ctrl.get(n - d - 1..).map(<[Vec2]>::to_vec).unwrap_or_default()
    } else {
        iso.ctrl.iter().take(d + 1).rev().copied().collect()
    };
    if bez.len() != d + 1 {
        return Err(bad(cmd, format!("`{id}` could not be extended")));
    }
    let reach = piece(&bez, 1.0 + REACH).ok_or_else(|| bad(cmd, format!("`{id}` could not be extended")))?;
    // The first curve in the way along the extension, by its parameter along it.
    let hits = super::sketch_freeform::extension_hits(sk, ci, &reach, cmd)?;
    let start = reach.start();
    let (s, q, cutter) = hits
        .into_iter()
        .map(|(q, oi)| (reach.closest_param(q), q, oi))
        .filter(|(s, q, _)| *s > 1e-9 && q.dist(start) > 1e-7)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .ok_or_else(|| bad(cmd, format!("nothing is in the way of `{id}` to extend it to")))?;
    Ok(Aim { at_end, iso, bez, t: 1.0 + REACH * s, q, cutter })
}

/// The piece `sketch.extend` would add to open spline `ci` from its end nearest `hover_pos`, as
/// points from that end, for the viewport to show before the click. None when it cannot grow.
pub fn extend_spline_preview(sk: &Sketch, ci: usize, hover_pos: Vec2) -> Option<Vec<Vec2>> {
    let aim = aim(sk, ci, hover_pos, "sketch.extend").ok()?;
    Some(piece(&aim.bez, aim.t)?.polyline(1e-3))
}

/// Extend open spline `ci` from its end nearest `at`. Returns the id of the point it reaches.
pub(super) fn extend_spline(sk: &mut Sketch, ci: usize, at: Vec2, cmd: &str) -> Result<String> {
    let id = sk.curves.get(ci).map(|c| c.id.clone()).unwrap_or_default();
    let Aim { at_end, iso, mut bez, t, q, cutter } = aim(sk, ci, at, cmd)?;
    let (d, n) = (iso.degree, iso.ctrl.len());
    let grown = carried(&bez, t);
    // A point the sketch already has at the stop (another curve's end) is joined, not doubled.
    let ends_at = super::sketch_modify::stop_point(sk, ci, q);
    let end_point = sk.curves.get(ci).and_then(|c| c.kind.ends()).map(|(a, b)| if at_end { b } else { a });
    let original = sk.curves.get(ci).map(|c| c.kind.point_ids()).unwrap_or_default();
    // The points that move or go when the spline grows in place: the end span's, and those the
    // knot insertion replaced.
    let mut changed: Vec<usize> =
        if at_end { iso.ids.iter().skip(n - d).flatten().copied().collect() } else { iso.ids.iter().take(d).flatten().copied().collect() };
    let orphans: Vec<usize> = original.iter().copied().filter(|p| !iso.ids.contains(&Some(*p))).collect();
    changed.extend(&orphans);
    let held = changed.iter().any(|p| super::sketch_corner_freeform::held_by(sk, *p, &[ci]).is_some());
    if held {
        // A new spline from the end: the same polynomial from the end to the stop.
        let ext = piece(&bez, t).ok_or_else(|| bad(cmd, format!("`{id}` could not be extended")))?;
        let pts = match ext {
            Seg2::Cubic { p0, p1, p2, p3 } => vec![p0, p1, p2, p3],
            Seg2::Bezier { n, p } => p.get(..=usize::from(n)).map(<[Vec2]>::to_vec).unwrap_or_default(),
            _ => Vec::new(),
        };
        let first = end_point.ok_or_else(|| bad(cmd, format!("`{id}` has no end")))?;
        let Some(inner) = pts.get(1..pts.len().saturating_sub(1)) else { return Err(bad(cmd, format!("`{id}` could not be extended"))) };
        let mut ids = vec![first];
        for p in inner {
            ids.push(sk.add_point(*p, None)?);
        }
        let stop = match ends_at {
            Some(p) => p,
            None => sk.add_point(q, None)?,
        };
        ids.push(stop);
        sk.add_curve(CurveKind::Spline { pts: ids, control: true, degree: d as u8, periodic: false, nurbs: None, handles: Vec::new() }, None)?;
        if ends_at.is_none() {
            super::sketch_modify::pin(sk, stop, cutter)?;
        }
        return Ok(sk.points.get(stop).map(|x| x.id.clone()).unwrap_or_default());
    }
    // In place: the end span's points take the grown Bézier, and its far knots move out.
    bez = grown;
    let mut ctrl = iso.ctrl.clone();
    let mut knots = iso.knots.clone();
    let m = knots.len();
    if at_end {
        ctrl[n - d - 1..].copy_from_slice(&bez);
        let (lo, hi) = (knots[m - d - 2], knots[m - 1]);
        let far = lo + (hi - lo) * t;
        for k in knots.iter_mut().skip(m - d - 1) {
            *k = far;
        }
    } else {
        for (slot, p) in ctrl[..=d].iter_mut().zip(bez.iter().rev()) {
            *slot = *p;
        }
        let (lo, hi) = (knots[0], knots[d + 1]);
        let far = hi - (hi - lo) * t;
        for k in knots.iter_mut().take(d + 1) {
            *k = far;
        }
    }
    // The points insertion replaced are reused for the ones it made, then new points.
    let mut reuse = orphans.into_iter();
    let mut ids = Vec::with_capacity(n);
    for (p, keep) in ctrl.iter().zip(&iso.ids) {
        let index = match keep {
            Some(i) => *i,
            None => match reuse.next() {
                Some(i) => i,
                None => sk.add_point(*p, None)?,
            },
        };
        if let Some(pt) = sk.points.get_mut(index) {
            pt.pos = *p;
        }
        ids.push(index);
    }
    let unused: Vec<usize> = reuse.collect();
    let nurbs = Nurbs { knots, weights: Vec::new() };
    nurbs.check(ids.len(), d as u8).map_err(|e| bad(cmd, format!("`{id}`: {e}")))?;
    let stop = if at_end { ids[n - 1] } else { ids[0] };
    if let Some(cu) = sk.curves.get_mut(ci) {
        cu.kind = CurveKind::Spline { pts: ids, control: true, degree: d as u8, periodic: false, nurbs: Some(nurbs), handles: Vec::new() };
    }
    let stop_id = sk.points.get(stop).map(|x| x.id.clone()).unwrap_or_default();
    match ends_at {
        Some(other) if other != stop => {
            super::sketch::add_c(sk, solidcraft_sketch::ConstraintKind::Coincident { p: stop, q: other })?;
        }
        Some(_) => {}
        None => super::sketch_modify::pin(sk, stop, cutter)?,
    }
    let unused: Vec<usize> = unused.into_iter().filter(|p| *p != 0 && !sk.curves.iter().any(|c| c.kind.uses(*p))).collect();
    if !unused.is_empty() {
        sk.remove_points(&unused);
    }
    Ok(stop_id)
}

/// A conic's rational quadratic Bézier from the end it grows from (index 0) to the end it grows
/// past (index 2), as homogeneous points (x w, y w, w): the end weights 1, the apex's `rho / (1 -
/// rho)`.
type Homogeneous = [[f64; 3]; 3];

/// The point of the conic `h`'s own quadratic (its homogeneous polynomial, carried on past 1)
/// that the blossom gives at `(u, v)`: the curve's point at `u == v`, and with `(u, u)` and
/// `(v, v)` the middle control point of its piece from `u` to `v`.
fn blossom(h: &Homogeneous, u: f64, v: f64) -> [f64; 3] {
    let (b0, b1, b2) = ((1.0 - u) * (1.0 - v), (1.0 - u) * v + u * (1.0 - v), u * v);
    [0, 1, 2].map(|i| b0 * h[0][i] + b1 * h[1][i] + b2 * h[2][i])
}

/// The conic piece of `h` from parameter `u` to `v`, exactly, in the sketch's form (end weights
/// 1, the middle `w`): the blossoms' points, the weights brought to that form by the Möbius
/// change of parameter that keeps the curve. None where a weight is not positive (the piece
/// would run through infinity, or round past half an ellipse) or the result is not finite.
fn conic_piece(h: &Homogeneous, u: f64, v: f64) -> Option<Seg2> {
    let [p0, p1, p2] = [blossom(h, u, u), blossom(h, u, v), blossom(h, v, v)];
    if !(p0[2] > 0.0 && p1[2] > 0.0 && p2[2] > 0.0) {
        return None;
    }
    let at = |p: [f64; 3]| Vec2::new(p[0] / p[2], p[1] / p[2]);
    let (a, apex, b) = (at(p0), at(p1), at(p2));
    let w = p1[2] / (p0[2] * p2[2]).sqrt();
    (a.is_finite() && apex.is_finite() && b.is_finite() && w.is_finite() && w > 0.0).then_some(Seg2::Conic { a, apex, b, w })
}

/// The point nearer `at` of conic `ci`'s two ends, as `Some(true)` for its `b` end. None when
/// `ci` is not a conic.
pub fn conic_end_at(sk: &Sketch, ci: usize, at: Vec2) -> Option<bool> {
    let CurveKind::Conic { a, b, .. } = sk.curves.get(ci)?.kind else { return None };
    let (qa, qb) = (sk.point(a)?, sk.point(b)?);
    (qa.dist(qb) > 1e-9).then(|| at.dist(qb) <= at.dist(qa))
}

/// Where conic `ci` grows from its end nearest `at`: that end (`at_end` for `b`), its Bézier
/// from the other end, the parameter `t` (> 1) it is carried on to, and the point there with the
/// curve that stops it.
struct ConicAim {
    at_end: bool,
    h: Homogeneous,
    t: f64,
    q: Vec2,
    cutter: usize,
}

fn conic_aim(sk: &Sketch, ci: usize, at: Vec2, cmd: &str) -> Result<ConicAim> {
    let id = sk.curves.get(ci).map(|c| c.id.clone()).unwrap_or_default();
    let failed = || bad(cmd, format!("`{id}` could not be extended"));
    let Some(CurveKind::Conic { a, b, apex, rho }) = sk.curves.get(ci).map(|c| c.kind.clone()) else { return Err(failed()) };
    let at_end = conic_end_at(sk, ci, at).ok_or_else(failed)?;
    let (pa, pb, pm) = (sk.point(a).ok_or_else(failed)?, sk.point(b).ok_or_else(failed)?, sk.point(apex).ok_or_else(failed)?);
    let w = rho / (1.0 - rho);
    if !(w.is_finite() && w > 0.0) {
        return Err(failed());
    }
    let (from, to) = if at_end { (pa, pb) } else { (pb, pa) };
    let h: Homogeneous = [[from.x, from.y, 1.0], [pm.x * w, pm.y * w, w], [to.x, to.y, 1.0]];
    // As far on as the spline's end span looks, and nearer where the piece would run through
    // infinity (a hyperbola's branch) first.
    let mut reach_t = 1.0 + REACH;
    let mut reach = conic_piece(&h, 1.0, reach_t);
    for _ in 0..60 {
        if reach.is_some() {
            break;
        }
        reach_t = 1.0 + (reach_t - 1.0) / 2.0;
        reach = conic_piece(&h, 1.0, reach_t);
    }
    let reach = reach.ok_or_else(failed)?;
    let hits = super::sketch_freeform::extension_hits(sk, ci, &reach, cmd)?;
    let start = reach.start();
    let (s, q, cutter) = hits
        .into_iter()
        .map(|(q, oi)| (reach.closest_param(q), q, oi))
        .filter(|(s, q, _)| *s > 1e-9 && q.dist(start) > 1e-7)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .ok_or_else(|| bad(cmd, format!("nothing is in the way of `{id}` to extend it to")))?;
    // `s` is the parameter of the piece in the sketch's form; the piece's own parameter `u`
    // (on 1..reach_t) differs by the Möbius change that made its end weights equal:
    // u = s / (k (1 - s) + s), k = sqrt(end weight / start weight).
    let (w0, w2) = (blossom(&h, 1.0, 1.0)[2], blossom(&h, reach_t, reach_t)[2]);
    let k = (w2 / w0).sqrt();
    let u = s / (k * (1.0 - s) + s);
    let t = 1.0 + u * (reach_t - 1.0);
    if !(t.is_finite() && t > 1.0) {
        return Err(failed());
    }
    Ok(ConicAim { at_end, h, t, q, cutter })
}

/// The piece `sketch.extend` would add to conic `ci` from its end nearest `hover_pos`, as points
/// from that end, for the viewport to show before the click. None when it cannot grow.
pub fn extend_conic_preview(sk: &Sketch, ci: usize, hover_pos: Vec2) -> Option<Vec<Vec2>> {
    let aim = conic_aim(sk, ci, hover_pos, "sketch.extend").ok()?;
    Some(conic_piece(&aim.h, 1.0, aim.t)?.polyline(1e-3))
}

/// Extend conic `ci` from its end nearest `at` along the conic itself, out to the first curve in
/// its way. A free end grows in place: the conic keeps its id and its far end, and its end and
/// apex points move onto the longer piece of the same conic (exact: the conic's own rational
/// quadratic carried on, [`conic_piece`]). An end or apex that something else holds stays, and
/// the extension is a new conic from that end instead, as it is where the longer piece would round
/// past half an ellipse. Returns the id of the point it reaches.
pub(super) fn extend_conic(sk: &mut Sketch, ci: usize, at: Vec2, cmd: &str) -> Result<String> {
    let id = sk.curves.get(ci).map(|c| c.id.clone()).unwrap_or_default();
    let failed = || bad(cmd, format!("`{id}` could not be extended"));
    let ConicAim { at_end, h, t, q, cutter } = conic_aim(sk, ci, at, cmd)?;
    let Some(CurveKind::Conic { a, b, apex, .. }) = sk.curves.get(ci).map(|c| c.kind.clone()) else { return Err(failed()) };
    let end = if at_end { b } else { a };
    // A point the sketch already has at the stop (another curve's end) is joined, not doubled.
    let ends_at = super::sketch_modify::stop_point(sk, ci, q);
    let held = [end, apex].iter().any(|p| super::sketch_corner_freeform::held_by(sk, *p, &[ci]).is_some());
    let rho_of = |w: f64| w / (1.0 + w);
    let grown = conic_piece(&h, 0.0, t);
    let stop = match grown {
        Some(Seg2::Conic { apex: grown_apex, b: grown_end, w, .. }) if !held => {
            for (p, to) in [(end, grown_end), (apex, grown_apex)] {
                let Some(pt) = sk.points.get_mut(p) else { return Err(failed()) };
                pt.pos = to;
            }
            if let Some(CurveKind::Conic { rho, .. }) = sk.curves.get_mut(ci).map(|c| &mut c.kind) {
                *rho = rho_of(w);
            }
            end
        }
        _ => {
            // A new conic from the end: the same conic from the end to the stop.
            let Some(Seg2::Conic { apex: ext_apex, b: ext_end, w, .. }) = conic_piece(&h, 1.0, t) else { return Err(failed()) };
            let new_apex = sk.add_point(ext_apex, None)?;
            let stop = match ends_at {
                Some(p) => p,
                None => sk.add_point(ext_end, None)?,
            };
            sk.add_curve(CurveKind::Conic { a: end, b: stop, apex: new_apex, rho: rho_of(w) }, None)?;
            stop
        }
    };
    let stop_id = sk.points.get(stop).map(|x| x.id.clone()).unwrap_or_default();
    match ends_at {
        Some(other) if other != stop => {
            super::sketch::add_c(sk, solidcraft_sketch::ConstraintKind::Coincident { p: stop, q: other })?;
        }
        Some(_) => {}
        None => super::sketch_modify::pin(sk, stop, cutter)?,
    }
    Ok(stop_id)
}
