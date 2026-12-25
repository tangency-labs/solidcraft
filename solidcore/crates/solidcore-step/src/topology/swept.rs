//! Swept, offset and open-conic geometry as exact schema 4 kinds. STEP's SURFACE_OF_REVOLUTION
//! becomes a `placed_revolution` (u the angle, v the profile's parameter, as STEP has them);
//! SURFACE_OF_LINEAR_EXTRUSION becomes a spline surface, the profile as an exact (rational)
//! B-spline times degree 1 along the extrusion vector (a circle extruded along its axis, and a
//! circle revolved in a plane through the axis, become the cylinder and ring torus they are, so
//! whole turns keep a periodic parameter); OFFSET_SURFACE of an analytic surface
//! becomes that surface moved along its normal, and of a spline (or a sweep read as one) the
//! kernel's certified bicubic offset of it over its own (u, v); HYPERBOLA and PARABOLA become exact rational
//! quadratic and quadratic splines.
//!
//! Profiles are bounded where the face needs them: a line, a conic or an open conic over the
//! parameters of the face's boundary points (with a margin), a closed conic starting at the
//! face's seam or in the widest gap between them, so its seam lies outside the face. A
//! revolved profile stops where it meets the axis (beyond it the surface would fold over). The
//! surfaces' parameters may differ from STEP's (an extrusion's v, a conic's rational
//! parameter); pcurves and domains come from the records, never from STEP's parameters.

use crate::vec::Vec3Geom as _;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcore_record::Vec3;
use solidcore_record::brep::{Curve as BCurve, Surface as BSurface};

use super::{MAX_NESTING, R, frame, map_bspline_curve, unsupported, v3};
use crate::assembly::SweptSurface;
use crate::geom::{Axis1, Curve, P3, Placement, Surface};
use crate::kernel::CurveEval;
use solidcore::math::det;
use solidcore_record::brep::Frame;
use std::sync::Arc;

/// Margin around a face's parameters on a profile, as a fraction of their span.
const MARGIN: f64 = 0.1;
/// Most parameter step of one rational quadratic hyperbola piece (its weight `cosh(step / 2)`
/// stays near 1).
const HYPERBOLA_STEP: f64 = 1.0;
/// Most hyperbola pieces.
const MAX_PIECES: usize = 64;
/// Samples when looking for where a revolved profile meets its axis.
const AXIS_SAMPLES: usize = 128;

/// Points of a face's boundary (its edges sampled) and of its seam edges (used twice), and each
/// of its edge loops walked in order (each use sampled the way the loop runs it), and each
/// boundary edge's curve with its parameter range on it.
#[derive(Default)]
pub(crate) struct Extent {
    pub points: Vec<Vec3>,
    pub seam: Vec<Vec3>,
    pub walks: Vec<Vec<Vec3>>,
    /// Each boundary edge's curve and its parameter range: its support bounds the face's heights
    /// between samples — an edge's height peak can fall between its nine points, and a cone read
    /// as its cylinder or plane must stay within `tol` over the whole boundary.
    pub curves: Vec<(BCurve, [f64; 2])>,
}

fn p3(v: Vec3) -> P3 {
    [v.x, v.y, v.z]
}

/// The hyperbola branch `a cosh t X + b sinh t Y` from `t0` to `t1` (t0 < t1) as rational
/// quadratic pieces whose knots are the pieces' end parameters.
pub(super) fn hyperbola_spline(p: &Placement, a: f64, b: f64, t0: f64, t1: f64) -> BCurve {
    let n = (((t1 - t0) / HYPERBOLA_STEP).ceil() as usize).clamp(1, MAX_PIECES);
    let dt = (t1 - t0) / n as f64;
    let w = det::cosh(0.5 * dt);
    let at = |c: f64, s: f64| p.at(a * c, b * s, 0.0);
    let mut knots = vec![t0; 3];
    let first = at(det::cosh(t0), det::sinh(t0));
    let mut homogeneous = vec![[first[0], first[1], first[2], 1.0]];
    for i in 0..n {
        let ta = t0 + dt * i as f64;
        let (tm, tb) = (ta + 0.5 * dt, ta + dt);
        let m = at(det::cosh(tm) / w, det::sinh(tm) / w);
        homogeneous.push([m[0] * w, m[1] * w, m[2] * w, w]);
        let e = at(det::cosh(tb), det::sinh(tb));
        homogeneous.push([e[0], e[1], e[2], 1.0]);
        let k = if i + 1 == n { t1 } else { tb };
        knots.extend([k, k]);
    }
    knots.push(t1);
    BCurve::RationalSpline { knots, homogeneous }
}

/// The parabola `f t² X + 2 f t Y` from `t0` to `t1` (t0 < t1): one quadratic Bézier on knots
/// `t0, t1`, so its parameter is STEP's t exactly.
pub(super) fn parabola_spline(p: &Placement, f: f64, t0: f64, t1: f64) -> BCurve {
    let at = |t: f64| p.at(f * t * t, 2.0 * f * t, 0.0);
    // The end tangents meet at f·(t0·t1, t0 + t1).
    let mid = p.at(f * t0 * t1, f * (t0 + t1), 0.0);
    BCurve::Spline { knots: vec![t0, t0, t0, t1, t1, t1], points: vec![at(t0), mid, at(t1)] }
}

/// The STEP line from `t0` to `t1` as a degree-1 spline on knots `t0, t1`: STEP's parameter.
fn line_spline(origin: P3, direction: P3, magnitude: f64, t0: f64, t1: f64) -> BCurve {
    let at = |t: f64| {
        let mut p = [0.0; 3];
        for ((p, o), d) in p.iter_mut().zip(origin).zip(direction) {
            *p = o + d * magnitude * t;
        }
        p
    };
    BCurve::Spline { knots: vec![t0, t0, t1, t1], points: vec![at(t0), at(t1)] }
}

/// A polyline as a degree-1 spline: segment i on [i, i + 1], as STEP has it.
fn polyline_spline(points: &[P3]) -> BCurve {
    let n = points.len();
    let mut knots = vec![0.0];
    knots.extend((0..n).map(|i| i as f64));
    knots.push(n.saturating_sub(1) as f64);
    BCurve::Spline { knots, points: points.to_vec() }
}

/// A curve under its SURFACE_CURVE and TRIMMED_CURVE wrappers.
fn basis(c: &Curve) -> R<&Curve> {
    let mut c = c;
    for _ in 0..=MAX_NESTING {
        match c {
            Curve::SurfaceCurve { curve_3d, .. } => c = curve_3d,
            Curve::Trimmed { basis, .. } => c = basis,
            _ => return Ok(c),
        }
    }
    Err("profile curves nested too deeply".into())
}

/// The conic angle of a point in the conic's plane.
fn conic_angle(p: &Placement, radii: [f64; 2], q: Vec3) -> f64 {
    let d = q - v3(p.origin);
    det::atan2(d.dot(v3(p.y())) / radii[1], d.dot(v3(p.ref_direction)) / radii[0])
}

/// The STEP parameter of `q` (a point on, or projected into the plane of, a planar curve):
/// angle, hyperbola or parabola parameter, or line parameter.
fn planar_param(c: &Curve, q: Vec3) -> Option<f64> {
    let local = |p: &Placement| {
        let d = q - v3(p.origin);
        (d.dot(v3(p.ref_direction)), d.dot(v3(p.y())))
    };
    let t = match c {
        Curve::Line { origin, direction, magnitude } => (q - v3(*origin)).dot(v3(*direction)) / magnitude,
        Curve::Circle { position, radius } => conic_angle(position, [*radius; 2], q),
        Curve::Ellipse { position, semi_axis_1, semi_axis_2 } => conic_angle(position, [*semi_axis_1, *semi_axis_2], q),
        Curve::Hyperbola { position, semi_imag_axis, .. } => det::asinh(local(position).1 / semi_imag_axis),
        Curve::Parabola { position, focal_dist } => local(position).1 / (2.0 * focal_dist),
        _ => return None,
    };
    t.is_finite().then_some(t)
}

/// [min, max] of the parameters, or `None` without any.
fn range(ts: &[f64]) -> Option<(f64, f64)> {
    let (lo, hi) = ts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| (a.min(*t), b.max(*t)));
    (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

/// The widest gap round the circle that the arcs (angle ranges, low end first, each less than a
/// turn) leave uncovered: (where it starts, its width).
fn widest_gap(arcs: &[(f64, f64)]) -> Option<(f64, f64)> {
    let mut a: Vec<(f64, f64)> = arcs
        .iter()
        .filter(|(lo, hi)| lo.is_finite() && hi.is_finite())
        .map(|(lo, hi)| (lo.rem_euclid(TAU), lo.rem_euclid(TAU) + (hi - lo)))
        .collect();
    a.sort_by(|x, y| x.0.total_cmp(&y.0));
    let first = a.first()?.0;
    // Swept from the first arc's start: the farthest any arc so far reaches, and the widest gap
    // after it, the last one closing round to the first arc a turn on. An arc reaching past a
    // turn from the first start covers the start of the sweep too: the reach starts there.
    let wrapped = a.iter().map(|(_, hi)| hi - TAU).fold(f64::NEG_INFINITY, f64::max);
    let (mut reach, mut best) = (wrapped, (0.0, f64::NEG_INFINITY));
    for (lo, hi) in a.iter().copied().chain(std::iter::once((first + TAU, first + TAU))) {
        if lo - reach > best.1 {
            best = (reach, lo - reach);
        }
        reach = reach.max(hi);
    }
    // A gap before the first start is the one after the last arc, a turn back.
    if best.0 < first {
        best.0 += TAU;
    }
    // Arcs reaching round past the first one's start leave no gap there.
    (best.1 > 0.0).then_some(best).or(Some((reach, 0.0)))
}

/// The angle all the given angles share (within 1e-6 rad), if there are any.
fn common_angle(angles: &[f64]) -> Option<f64> {
    let first = *angles.first()?;
    let off = |a: f64| ((a - first) + 0.5 * TAU).rem_euclid(TAU) - 0.5 * TAU;
    angles.iter().all(|a| off(*a).abs() < 1e-6).then_some(first)
}

/// A profile's parameter range: where the face is (`inner`) and the bounded range with its
/// margin (`outer`), or a whole closed conic from a start angle.
enum Span {
    Open { inner: (f64, f64), outer: (f64, f64) },
    Turn { start: f64 },
}

/// The range a profile is built over, from the parameters of the face's points on it, of its
/// seam points and of its loops walked in order (`walks`); `closed` for a circle or ellipse.
///
/// On a closed profile a loop that turns once round it (a band between two closed edges round
/// an extruded ellipse) needs the whole turn: started at the seam the face has, else at the
/// loop's first vertex, where the seams then added meet it. Otherwise the face covers the
/// angles its loops sweep between their samples, and the profile is bounded across the widest
/// gap they leave (the samples alone leave gaps between them however the face lies).
fn span(ts: &[f64], seam: &[f64], walks: &[Vec<f64>], closed: bool) -> R<Span> {
    if closed {
        if let Some(s) = common_angle(seam) {
            return Ok(Span::Turn { start: s });
        }
        let mut arcs = Vec::new();
        for w in walks {
            let Some(&first) = w.first() else { continue };
            let (mut at, mut lo, mut hi) = (first, first, first);
            for t in w.iter().skip(1) {
                at += wrap(t - at);
                (lo, hi) = (lo.min(at), hi.max(at));
            }
            if (at - first).abs() > 0.5 * TAU || hi - lo >= TAU {
                return Ok(Span::Turn { start: first });
            }
            arcs.push((lo, hi));
        }
        // Each point covers its own angle (a vertex loop's, which no walk passes).
        arcs.extend(ts.iter().map(|t| (*t, *t)));
        let (gap_start, gap) = widest_gap(&arcs).ok_or("a face without boundary points")?;
        let covered = TAU - gap;
        if gap < 1e-3 {
            return Ok(Span::Turn { start: gap_start + gap });
        }
        let start = gap_start + gap;
        let m = (MARGIN * covered + 1e-3).min(0.25 * gap);
        return Ok(Span::Open { inner: (start, start + covered), outer: (start - m, start + covered + m) });
    }
    let (lo, hi) = range(ts).ok_or("a face without boundary points")?;
    let m = MARGIN * (hi - lo) + 1e-3 * (1.0 + lo.abs().max(hi.abs()));
    Ok(Span::Open { inner: (lo, hi), outer: (lo - m, hi + m) })
}

/// [`span`] of a closed profile, for the tests: the whole turn from a start, or the range the
/// face is in.
#[cfg(test)]
#[derive(Debug)]
pub(super) enum SpanForTests {
    Turn(f64),
    Open((f64, f64)),
}

#[cfg(test)]
pub(super) fn span_for_tests(ts: &[f64], seam: &[f64], walks: &[Vec<f64>]) -> SpanForTests {
    match span(ts, seam, walks, true) {
        Ok(Span::Turn { start }) => SpanForTests::Turn(start),
        Ok(Span::Open { inner, .. }) => SpanForTests::Open(inner),
        Err(e) => SpanForTests::Open((f64::NAN, e.len() as f64)),
    }
}

/// `x` wrapped into (−π, π].
fn wrap(x: f64) -> f64 {
    x - (x / TAU).round() * TAU
}

/// A conic's NURBS form over `[lo, hi]` in angle.
fn form(c: BCurve, lo: f64, hi: f64) -> R<BCurve> {
    Ok(crate::kernel::form::curve(&c, [lo, hi]).ok_or_else(|| unsupported("a conic profile of more than one turn"))?.0)
}

/// The profile over its span as an exact spline (B-spline and polyline profiles whole).
fn bounded(c: &Curve, s: Span) -> R<BCurve> {
    let (lo, hi) = match s {
        Span::Open { outer, .. } => outer,
        Span::Turn { start } => (start, start + TAU),
    };
    if !(lo < hi && lo.is_finite() && hi.is_finite()) {
        return Err("a profile without extent".into());
    }
    Ok(match c {
        Curve::Line { origin, direction, magnitude } => line_spline(*origin, *direction, *magnitude, lo, hi),
        // A circle or ellipse as its NURBS form (`form::curve`), the one its edges carry: the swept
        // surface's parameter along the profile is then theirs, and their pcurves are straight.
        Curve::Circle { position, radius } => form(BCurve::Circle { frame: super::frame(position), radius: *radius }, lo, hi)?,
        Curve::Ellipse { position, semi_axis_1, semi_axis_2 } => {
            form(BCurve::Ellipse { frame: super::frame(position), radii: [*semi_axis_1, *semi_axis_2] }, lo, hi)?
        }
        Curve::Hyperbola { position, semi_axis, semi_imag_axis } => {
            if hi - lo > HYPERBOLA_STEP * MAX_PIECES as f64 {
                return Err(unsupported("a hyperbola profile that long"));
            }
            hyperbola_spline(position, *semi_axis, *semi_imag_axis, lo, hi)
        }
        Curve::Parabola { position, focal_dist } => parabola_spline(position, *focal_dist, lo, hi),
        _ => return Err(unsupported("this profile curve")),
    })
}

/// A profile that needs no bounds (a B-spline, a polyline), if it is one.
fn whole(c: &Curve) -> R<Option<BCurve>> {
    Ok(match c {
        Curve::BSpline(b) => Some(map_bspline_curve(b)?),
        Curve::Polyline(points) => {
            if points.len() < 2 || points.len() > super::MAX_SPLINE_POINTS || points.windows(2).any(|w| w.first() == w.get(1)) {
                return Err(unsupported(format!("a polyline profile of {} points", points.len())));
            }
            Some(polyline_spline(points))
        }
        Curve::Line { .. } | Curve::Circle { .. } | Curve::Ellipse { .. } | Curve::Hyperbola { .. } | Curve::Parabola { .. } => None,
        Curve::OffsetCurve3d { .. } => return Err(unsupported("an OFFSET_CURVE_3D profile")),
        Curve::Replica { .. } => return Err(unsupported("a CURVE_REPLICA profile")),
        Curve::Trimmed { .. } | Curve::SurfaceCurve { .. } => return Err(unsupported("nested profile curves")),
    })
}

/// The middle parameter of a TRIMMED_CURVE trimmed by parameters (on a closed conic, the
/// middle of the arc its sense runs over).
fn trimmed_middle(c: &Curve) -> Option<f64> {
    let (a, b) = trimmed_range(c)?;
    let m = 0.5 * (a + b);
    m.is_finite().then_some(m)
}

/// A trimmed profile's range on its basis, low end first, where both trims are parameters: on
/// a closed basis (a circle, an ellipse) the way round `sense` gives.
fn trimmed_range(c: &Curve) -> Option<(f64, f64)> {
    let Curve::Trimmed { basis, trim_1, trim_2, sense, .. } = c else { return None };
    let param = |t: &[crate::geom::Trim]| {
        t.iter().find_map(|x| match x {
            crate::geom::Trim::Parameter(p) => Some(*p),
            crate::geom::Trim::Point(_) => None,
        })
    };
    let (a, mut b) = (param(trim_1)?, param(trim_2)?);
    if is_closed(basis) {
        b = if *sense { a + (b - a).rem_euclid(TAU) } else { a - (a - b).rem_euclid(TAU) };
    }
    let (lo, hi) = (a.min(b), a.max(b));
    (lo.is_finite() && hi.is_finite() && lo < hi).then_some((lo, hi))
}

fn is_closed(c: &Curve) -> bool {
    matches!(c, Curve::Circle { .. } | Curve::Ellipse { .. })
}

/// SURFACE_OF_REVOLUTION: the profile turned about the axis, u the angle and v the profile's
/// parameter (`forward: false`), so the natural normal is ∂S/∂angle × ∂S/∂profile, STEP's.
fn revolution(profile: &Curve, axis: &Axis1, ext: &Extent) -> R<BSurface> {
    revolution_of(profile, axis, ext, None)
}

/// [`revolution`] of a profile whose distance from the axis is known: `tube` is a torus's
/// major and minor radius where the profile is its tube's circle ([`torus_revolved`]), the
/// circle's centre from the axis and its radius as the file gives them.
fn revolution_of(profile: &Curve, axis: &Axis1, ext: &Extent, tube: Option<(f64, f64)>) -> R<BSurface> {
    let c = basis(profile)?;
    let (o, k) = (v3(axis.origin), v3(axis.direction));
    let k = k.normalized().ok_or("a revolution about no direction")?;
    let curve = match whole(c)? {
        Some(curve) => curve,
        None => {
            // The meridian half-plane the profile lies in: the radial direction of its point
            // farthest from the axis among a few.
            let radial = |q: Vec3| {
                let d = q - o;
                d - k * d.dot(k)
            };
            let probe = |t: f64| c.point(t).map(v3);
            let mut e = None::<Vec3>;
            let mut best = 0.0;
            // A trimmed profile's own middle says which side of the axis it is on (a profile
            // across the axis covers the surface twice, once each way round).
            let probes = match trimmed_middle(profile) {
                Some(t) => vec![t],
                None => vec![-1.0, 0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0],
            };
            for t in probes {
                if let Some(r) = probe(t).map(radial)
                    && r.len() > best
                {
                    best = r.len();
                    e = r.normalized();
                }
            }
            let e = e.ok_or_else(|| unsupported("a profile on its axis"))?;
            // Each boundary point turned into the meridian plane, then its profile parameter:
            // on whichever side of the axis the profile has a point where it lands.
            let meridian = |q: Vec3| ((q - o).dot(k), radial(q).len());
            let param = |q: Vec3| {
                let (h, r) = meridian(q);
                [e, -e]
                    .into_iter()
                    .filter_map(|side| {
                        let at = o + k * h + side * r;
                        let t = planar_param(c, at)?;
                        Some((t, probe(t)?.dist(at)))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(t, _)| t)
            };
            let ts: Vec<f64> = ext.points.iter().filter_map(|q| param(*q)).collect();
            let seam: Vec<f64> = ext.seam.iter().filter_map(|q| param(*q)).collect();
            let walks: Vec<Vec<f64>> = ext.walks.iter().map(|w| w.iter().filter_map(|q| param(*q)).collect()).collect();
            // The profile's side of the axis where the face is.
            let mid = ts.get(ts.len() / 2).copied().ok_or("a face without boundary points")?;
            let e = probe(mid).map(radial).and_then(|r| r.normalized()).unwrap_or(e);
            // A trimmed profile is the file's range of its basis exactly; otherwise the face's
            // reach along it.
            let s = match trimmed_range(profile) {
                Some(r) => Span::Open { inner: r, outer: r },
                None => span(&ts, &seam, &walks, is_closed(c))?,
            };
            // Stop where the profile meets the axis outside the face: a circle or ellipse that
            // meets it is its whole arc on the face's side, pole to pole (closed form), so a face
            // with one bound around the axis reaches its pole and nothing folds over; another
            // profile stops where it crosses.
            let face_mid = match s {
                Span::Open { inner, .. } => 0.5 * (inner.0 + inner.1),
                Span::Turn { start } => start + (mid - start).rem_euclid(TAU),
            };
            let arc = conic_side_arc(c, o, e, face_mid, tube);
            let side = |t: f64| probe(t).map(|q| (q - o).dot(e));
            let s = match (s, arc) {
                (_, Some(arc)) => Span::Open { inner: arc, outer: arc },
                (Span::Open { inner, outer }, None) => {
                    let lo = crossing(&side, inner.0, outer.0).unwrap_or(outer.0);
                    let hi = crossing(&side, inner.1, outer.1).unwrap_or(outer.1);
                    Span::Open { inner, outer: (lo, hi) }
                }
                (turn, None) => turn,
            };
            let curve = bounded(c, s)?;
            match arc {
                Some(arc) => clip_form(curve, arc)?,
                None => curve,
            }
        }
    };
    Ok(revolved(curve, o, k))
}

/// An exact profile turned about the axis through `o` along the unit `k`: u the angle, v the
/// profile's parameter (`forward: false`), so the natural normal is ∂S/∂angle × ∂S/∂profile.
fn revolved(curve: BCurve, o: Vec3, k: Vec3) -> BSurface {
    let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    BSurface::PlacedRevolution { profile: Box::new(curve), origin: p3(o), axis: p3(k), matrix: identity, forward: false }
}

/// A torus whose tube reaches its axis (a spindle or horn torus: major radius at most the
/// minor, or written with a negative major radius, its tube on the other side of the axis) as
/// what it is, its tube's meridian circle revolved about its axis: ISO 10303-42 gives the torus
/// `C + (R + r cos v)(cos u X + sin u Y) + r sin v Z`, the revolution of the circle about `C`'s
/// Z through `C + R X` with the same normal (∂S/∂u × ∂S/∂v). The revolution keeps the tube's
/// arc on the face's side of the axis, pole to pole (`revolution`): the face's boundary, not a
/// degenerate torus's `select_outer`, says which part (the apple or the lemon) it is on.
fn torus_revolved(position: &Placement, major: f64, minor: f64, ext: &Extent) -> R<BSurface> {
    // The circle in the X–Z half-plane: its parameter from X towards Z, as the torus's v.
    let circle = Curve::Circle {
        position: Placement {
            origin: crate::geom::add(position.origin, crate::geom::scale(position.ref_direction, major)),
            axis: crate::geom::scale(position.y(), -1.0),
            ref_direction: position.ref_direction,
        },
        radius: minor,
    };
    revolution_of(&circle, &Axis1 { origin: position.origin, direction: position.axis }, ext, Some((major, minor)))
}

/// The arc of a circle or ellipse profile on the positive side of the plane through the axis
/// point `o` square to `e` (the face's side of its axis), as angles: the one round `near`, its
/// ends where the profile meets that plane; `None` for another profile, or one that does not
/// meet it. On the conic `O + a cos t X + b sin t Y` the side is `s₀ + A cos t + B sin t =
/// s₀ + M cos(t − φ)`, zero at `φ ± acos(−s₀/M)`; a profile that only touches the axis (a horn
/// torus's tube) has its arc a whole turn, both ends at the touching point.
///
/// `tube` is a torus's major and minor radius where the profile is its tube's circle: `s₀` and
/// `M` are then those radii, as the file gives them. Worked out from the circle's centre they
/// are the difference of two points' coordinates, which for a horn torus off the origin comes
/// out a few units in the last place either side of touching: a miss (no arc, a form that runs
/// past the pole) or a crossing just short of it.
fn conic_side_arc(c: &Curve, o: Vec3, e: Vec3, near: f64, tube: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let (position, a, b) = match c {
        Curve::Circle { position, radius } => (position, *radius, *radius),
        Curve::Ellipse { position, semi_axis_1, semi_axis_2 } => (position, *semi_axis_1, *semi_axis_2),
        _ => return None,
    };
    let (ca, cb) = (a * v3(position.ref_direction).dot(e), b * v3(position.y()).dot(e));
    let (s0, m) = match tube {
        // The tube's centre lies along the circle's reference direction, on the side `e` is.
        Some((major, minor)) => (major * ca.signum(), minor.abs()),
        None => ((v3(position.origin) - o).dot(e), det::hypot(ca, cb)),
    };
    let ratio = -s0 / m;
    if !(m > 0.0 && (-1.0..=1.0).contains(&ratio)) {
        return None;
    }
    let half = det::acos(ratio);
    let phi = det::atan2(cb, ca);
    let centre = phi + ((near - phi) / TAU).round() * TAU;
    (centre.is_finite() && half > 0.0).then_some((centre - half, centre + half))
}

/// A conic's NURBS form (on its quarter grid) cut to the angles `arc` where it reaches past
/// them: the same curve at the same parameters (`bspline::segment`, exact knot insertion), so
/// it keeps the grid its edges' forms share and stops where the profile meets the axis.
fn clip_form(curve: BCurve, (a0, a1): (f64, f64)) -> R<BCurve> {
    use solidcore::eval::pcurve::segment;
    let BCurve::RationalSpline { knots, homogeneous } = curve else { return Ok(curve) };
    let (Some(&k0), Some(&k1)) = (knots.first(), knots.last()) else { return Err("a profile without knots".into()) };
    let (lo, hi) = (crate::kernel::form::param(a0).max(k0), crate::kernel::form::param(a1).min(k1));
    if lo <= k0 && hi >= k1 {
        return Ok(BCurve::RationalSpline { knots, homogeneous });
    }
    if !(lo < hi) {
        return Err(unsupported("a revolved profile on its axis"));
    }
    let degree = knots.len().checked_sub(homogeneous.len() + 1).ok_or("a profile's knots")?;
    let (knots, homogeneous) = segment(degree, &knots, &homogeneous, lo, hi).map_err(|e| format!("a revolved profile cut at its axis: {e}"))?;
    Ok(BCurve::RationalSpline { knots, homogeneous })
}

/// Going from `from` (where `side` is positive or zero) towards `to`, the first parameter
/// where `side` reaches zero, if it does.
fn crossing(side: &dyn Fn(f64) -> Option<f64>, from: f64, to: f64) -> Option<f64> {
    let s0 = side(from)?;
    let mut prev = (from, s0);
    for i in 1..=AXIS_SAMPLES {
        let t = from + (to - from) * i as f64 / AXIS_SAMPLES as f64;
        let s = side(t)?;
        if s.signum() != prev.1.signum() || s == 0.0 {
            let (mut a, mut b, fa) = (prev.0, t, prev.1);
            for _ in 0..100 {
                let m = 0.5 * (a + b);
                let fm = side(m)?;
                if fm.signum() == fa.signum() && fm != 0.0 {
                    a = m;
                } else {
                    b = m;
                }
            }
            return Some(b);
        }
        prev = (t, s);
    }
    None
}

/// SURFACE_OF_LINEAR_EXTRUSION: the profile as an exact spline along u, degree 1 along the
/// vector in v, over the face's reach along it.
fn extrusion(profile: &Curve, direction: P3, magnitude: f64, ext: &Extent) -> R<BSurface> {
    let c = basis(profile)?;
    let d = v3(direction) * magnitude;
    let dd = d.len2();
    if !(dd > 0.0 && dd.is_finite()) {
        return Err("an extrusion of no length".into());
    }
    let curve = match whole(c)? {
        Some(curve) => curve,
        None => {
            // Each boundary point slid along the vector onto the profile.
            let onto = |q: Vec3| -> Option<f64> {
                match c {
                    Curve::Line { origin, direction: e, magnitude: m } => {
                        // q − origin = s·m·e + v·d, least squares in (s, v).
                        let (e, r) = (v3(*e) * *m, q - v3(*origin));
                        let (a, b, cc) = (e.len2(), e.dot(d), dd);
                        let det = a * cc - b * b;
                        (det.abs() > 1e-12 * a * cc).then(|| (r.dot(e) * cc - r.dot(d) * b) / det)
                    }
                    Curve::Circle { position, .. }
                    | Curve::Ellipse { position, .. }
                    | Curve::Hyperbola { position, .. }
                    | Curve::Parabola { position, .. } => {
                        let n = v3(position.axis);
                        let dn = d.dot(n);
                        if !(dn.abs() > 1e-9 * d.len()) {
                            return None;
                        }
                        planar_param(c, q - d * ((q - v3(position.origin)).dot(n) / dn))
                    }
                    _ => None,
                }
            };
            let ts: Vec<f64> = ext.points.iter().filter_map(|q| onto(*q)).collect();
            if ts.len() < ext.points.len() {
                return Err(unsupported("an extrusion along its profile's plane"));
            }
            let seam: Vec<f64> = ext.seam.iter().filter_map(|q| onto(*q)).collect();
            let walks: Vec<Vec<f64>> = ext.walks.iter().map(|w| w.iter().filter_map(|q| onto(*q)).collect()).collect();
            let s = match trimmed_range(profile) {
                Some(r) => Span::Open { inner: r, outer: r },
                None => span(&ts, &seam, &walks, is_closed(c))?,
            };
            bounded(c, s)?
        }
    };
    extruded(curve, d, ext)
}

/// An exact profile (a spline) along u, degree 1 along the vector `d` in v, over the face's
/// reach along it.
fn extruded(curve: BCurve, d: Vec3, ext: &Extent) -> R<BSurface> {
    let dd = d.len2();
    if !(dd > 0.0 && dd.is_finite()) {
        return Err("an extrusion of no length".into());
    }
    let (knots, homogeneous, rational) = match curve {
        BCurve::Spline { knots, points } => (knots, points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect::<Vec<_>>(), false),
        BCurve::RationalSpline { knots, homogeneous } => (knots, homogeneous, true),
        _ => return Err("an extrusion profile".into()),
    };
    // v: the face's points' reach along the vector, less the profile's (its control points
    // bound it), with a margin.
    let along = |p: Vec3| p.dot(d) / dd;
    let (plo, phi) = range(&ext.points.iter().map(|p| along(*p)).collect::<Vec<_>>()).ok_or("a face without boundary points")?;
    let cs: Vec<f64> = homogeneous.iter().filter(|h| h[3] > 0.0).map(|h| along(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]))).collect();
    let (clo, chi) = range(&cs).ok_or("an extrusion profile")?;
    let (lo, hi) = (plo - chi, phi - clo);
    let m = MARGIN * (hi - lo) + 1e-3 / dd.sqrt();
    let (lo, hi) = (lo - m, hi + m);
    let shift = |h: &[f64; 4], s: f64| [h[0] + d.x * s * h[3], h[1] + d.y * s * h[3], h[2] + d.z * s * h[3], h[3]];
    let rows: Vec<Vec<[f64; 4]>> = homogeneous.iter().map(|h| vec![shift(h, lo), shift(h, hi)]).collect();
    let v_knots = vec![lo, lo, hi, hi];
    Ok(if rational {
        BSurface::RationalSpline { u_knots: knots, v_knots, homogeneous: rows }
    } else {
        BSurface::Spline { u_knots: knots, v_knots, points: rows.into_iter().map(|r| r.into_iter().map(|h| [h[0], h[1], h[2]]).collect()).collect() }
    })
}

/// An analytic surface moved `d` along its natural normal (every analytic kind's natural
/// normal points out of its axis, or along z × … for a plane): checked at each level. A spline
/// becomes its certified offset within `tol` ([`spline_offset`]).
fn offset(s: BSurface, d: f64, tol: f64, ext: &Extent, trim_uv: Option<[f64; 4]>, composed: bool) -> R<BSurface> {
    let bad = |what: &str| Err(format!("an offset {what}"));
    Ok(match s {
        BSurface::Plane { origin, u_axis, v_axis } => {
            let n = v3(u_axis).cross(v3(v_axis)).normalized().ok_or("a degenerate plane")?;
            BSurface::Plane { origin: p3(v3(origin) + n * d), u_axis, v_axis }
        }
        BSurface::Cylinder { frame, radius } => {
            if !(radius + d > 1e-9) {
                return bad("cylinder that collapses or turns inside out");
            }
            BSurface::Cylinder { frame, radius: radius + d }
        }
        BSurface::Sphere { frame, radius } => {
            if !(radius + d > 1e-9) {
                return bad("sphere that collapses or turns inside out");
            }
            BSurface::Sphere { frame, radius: radius + d }
        }
        BSurface::Cone { frame, radius_at_origin, half_angle } => {
            // The normal is (cos a, −sin a) in (radial, axial): the reference radius grows by
            // d / cos a, the angle stays.
            let r = radius_at_origin + d / det::cos(half_angle);
            if !(r >= 0.0 && r.is_finite()) {
                return bad("cone whose reference radius turns negative");
            }
            BSurface::Cone { frame, radius_at_origin: r, half_angle }
        }
        BSurface::Torus { frame, major_radius, minor_radius, tube_start } => {
            let r = minor_radius + d;
            if !(r > 1e-9 && r < major_radius) {
                return bad("torus that collapses or meets its axis");
            }
            BSurface::Torus { frame, major_radius, minor_radius: r, tube_start }
        }
        BSurface::PlacedRevolution { .. } if d == 0.0 => s,
        BSurface::Spline { .. } | BSurface::RationalSpline { .. } => spline_offset(&s, d, tol, ext, trim_uv, composed)?,
        _ => return Err(unsupported("an OFFSET_SURFACE of a spline or swept surface")),
    })
}

/// Intersect two `[u0, u1, v0, v1]` parameter boxes (sorting each axis first); `None` if either
/// box has non-finite bounds, is flat along u or v, or the intersection is empty.
fn intersect_strict_uv_box([au0, au1, av0, av1]: [f64; 4], [bu0, bu1, bv0, bv1]: [f64; 4]) -> Option<[f64; 4]> {
    if !(au0.is_finite()
        && au1.is_finite()
        && av0.is_finite()
        && av1.is_finite()
        && bu0.is_finite()
        && bu1.is_finite()
        && bv0.is_finite()
        && bv1.is_finite())
    {
        return None;
    }
    let (au0, au1, av0, av1) = (au0.min(au1), au0.max(au1), av0.min(av1), av0.max(av1));
    let (bu0, bu1, bv0, bv1) = (bu0.min(bu1), bu0.max(bu1), bv0.min(bv1), bv0.max(bv1));
    if !(au0 < au1 && av0 < av1 && bu0 < bu1 && bv0 < bv1) {
        return None;
    }
    let u0 = au0.max(bu0);
    let u1 = au1.min(bu1);
    let v0 = av0.max(bv0);
    let v1 = av1.min(bv1);
    (u0 < u1 && v0 < v1).then_some([u0, u1, v0, v1])
}

/// Accumulate a `RECTANGULAR_TRIMMED_SURFACE` box into an optional outer trim box.
fn intersect_uv_box(a: Option<[f64; 4]>, b: [f64; 4]) -> Option<[f64; 4]> {
    match a {
        None => intersect_strict_uv_box(b, b),
        Some(a) => intersect_strict_uv_box(a, b),
    }
}

/// Whether the closed segment from `a` to `b` intersects the closed rectangle `[u0, u1, v0, v1]`.
fn segment_intersects_box(a: [f64; 2], b: [f64; 2], [u0, u1, v0, v1]: [f64; 4]) -> bool {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (p, q) in [(-dx, a[0] - u0), (dx, u1 - a[0]), (-dy, a[1] - v0), (dy, v1 - a[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return false;
                }
                if t > t0 {
                    t0 = t;
                }
            } else {
                if t < t0 {
                    return false;
                }
                if t < t1 {
                    t1 = t;
                }
            }
        }
    }
    t0 <= t1
}

/// Distance from `p` to the closed 3D segment `a..=b`.
fn dist_to_segment_3d(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = b - a;
    let len2 = ab.len2();
    let t = if len2 > 0.0 { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t).dist(p)
}

/// Squared distance from `(u, v)` to the closed 2D segment `a..=b`.
fn dist2_to_segment_2d(u: f64, v: f64, a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((u - a[0]) * dx + (v - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (px, py) = (a[0] + t * dx - u, a[1] + t * dy - v);
    px * px + py * py
}

/// A face's trimmed region in base-spline `(u, v)`, bounded by its inverted outer and hole loops.
/// Uses even-odd parity across all closed loops so loop order and winding need not be assumed.
struct UvLoopRegion {
    /// Closed 2D polylines (`first == last`, at least 4 points each).
    loops: Vec<Vec<[f64; 2]>>,
    /// Per-loop `[u_min, u_max, v_min, v_max]` bounding box for quick rejection.
    boxes: Vec<[f64; 4]>,
    /// Squared boundary tolerance in `(u, v)`.
    edge_eps2: f64,
}

impl UvLoopRegion {
    fn new(loops: Vec<Vec<[f64; 2]>>, uv_box: [f64; 4]) -> Option<Self> {
        if loops.is_empty() || loops.iter().any(|l| l.len() < 4) {
            return None;
        }
        let scale = (uv_box[1] - uv_box[0]).max(uv_box[3] - uv_box[2]).max(1.0);
        let eps = 1e-9 * scale;
        let boxes = loops
            .iter()
            .map(|poly| {
                let (mut u0, mut u1, mut v0, mut v1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
                for &[u, v] in poly {
                    u0 = u0.min(u);
                    u1 = u1.max(u);
                    v0 = v0.min(v);
                    v1 = v1.max(v);
                }
                [u0 - eps, u1 + eps, v0 - eps, v1 + eps]
            })
            .collect();
        Some(Self { loops, boxes, edge_eps2: eps * eps })
    }
}

impl solidcore::offset::construction::sheets::FaceRegion for UvLoopRegion {
    fn place(&self, range: [f64; 4], _: &solidcore::offset::construction::sheets::Reach) -> solidcore::offset::construction::sheets::Place {
        use solidcore::offset::construction::sheets::Place;
        for (poly, b) in self.loops.iter().zip(&self.boxes) {
            if range[1] < b[0] || range[0] > b[1] || range[3] < b[2] || range[2] > b[3] {
                continue;
            }
            for (&a, &c) in poly.iter().zip(poly.iter().skip(1)) {
                if segment_intersects_box(a, c, range) {
                    return Place::Unknown;
                }
            }
        }
        let um = 0.5 * (range[0] + range[1]);
        let vm = 0.5 * (range[2] + range[3]);
        if self.contains(um, vm) { Place::Inside } else { Place::Outside }
    }

    fn needs_reach(&self) -> bool {
        false
    }

    fn contains(&self, u: f64, v: f64) -> bool {
        let mut inside = false;
        for (poly, b) in self.loops.iter().zip(&self.boxes) {
            if v < b[2] || v > b[3] || u > b[1] {
                continue;
            }
            for (&a, &c) in poly.iter().zip(poly.iter().skip(1)) {
                if dist2_to_segment_2d(u, v, a, c) <= self.edge_eps2 {
                    return true;
                }
                if (a[1] > v) != (c[1] > v) {
                    let x_cross = a[0] + (v - a[1]) * (c[0] - a[0]) / (c[1] - a[1]);
                    if u < x_cross {
                        inside = !inside;
                    }
                }
            }
        }
        inside
    }
}

/// The parameter region of a base spline over which the regularity/fold check may run.
enum OffsetUvRegion {
    /// Known non-empty `[u_min, u_max, v_min, v_max]` box from trim bounds and/or inverted face
    /// boundary points, optionally narrowed to the face's inverted outer and hole loops.
    Bounded { uv_box: [f64; 4], loops: Option<UvLoopRegion> },
    /// Neither face boundary points nor trim bounds were supplied: the face covers the whole
    /// spline domain.
    WholeSurface,
    /// Face boundary points (or trim bounds) were supplied, but the face's parameter region could
    /// not be determined reliably (e.g. a failed `drop_point` inversion, a boundary point whose
    /// `S + d n` misses by more than `tol`, or a flat box as in `curve_from_faces`). Keep `main`'s
    /// certified-offset path rather than refusing a fold found outside the unknown region.
    Unknown,
}

/// Parameter trim box inherited from `RECTANGULAR_TRIMMED_SURFACE` wrappers when the underlying
/// surface is a `Surface::BSpline` (whose STEP `(u, v)` matches the mapped record spline's knot
/// domain; swept surfaces may reparameterize and rely on `ext` inversion instead).
fn bspline_trim_uv(mut s: &Surface, mut trim_uv: Option<[f64; 4]>) -> Option<[f64; 4]> {
    for _ in 0..=MAX_NESTING {
        match s {
            Surface::BSpline(_) => return trim_uv,
            Surface::RectangularTrimmed { basis, u1, u2, v1, v2, .. } => {
                trim_uv = intersect_uv_box(trim_uv, [*u1, *u2, *v1, *v2]);
                s = basis;
            }
            Surface::Offset { basis, .. } => {
                s = basis;
            }
            _ => return None,
        }
    }
    None
}

/// The region of `base` that the face uses, narrowed by any `RECTANGULAR_TRIMMED_SURFACE` bounds
/// (`trim_uv`) and by inverting the face's boundary loops (`ext.walks`) or points (`ext.points`)
/// onto `base` (verifying that `S(u, v) + d n(u, v)` lands within `tol` of the boundary point,
/// falling back to dropping onto the exact `OffsetSurface` when `base` has a closer unrelated
/// bend). Returns `OffsetUvRegion::Unknown` if inversion fails, misses `tol`, or yields a
/// flat/empty box so the caller keeps `main`'s certified-offset path rather than refusing a fold
/// outside the unknown region.
#[allow(clippy::too_many_arguments)]
fn offset_face_uv_region(
    kernel: &solidcore::kernel::Kernel,
    s: &BSurface,
    base: &solidcore::nurbs::srf_basic::Surface,
    p: usize,
    q: usize,
    d: f64,
    tol: f64,
    ext: &Extent,
    trim_uv: Option<[f64; 4]>,
    composed: bool,
    refine_curves: bool,
) -> OffsetUvRegion {
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::math::Point3;
    use solidcore::nurbs::b_spline_surface::BSplineSurface;
    use solidcore::surface::surface::Surface as KernelSurface;
    use solidcore::surface::surface::p4::NoObject;
    use solidcore::surface::surface::p5::DropPointOptions;

    let u_knots = base.u_knots();
    let v_knots = base.v_knots();
    let (Some(&u_dom0), Some(&u_dom1)) = (u_knots.get(p), u_knots.get(base.cpts().len())) else {
        return OffsetUvRegion::Unknown;
    };
    let cols = base.cpts().first().map_or(0, Vec::len);
    let (Some(&v_dom0), Some(&v_dom1)) = (v_knots.get(q), v_knots.get(cols)) else {
        return OffsetUvRegion::Unknown;
    };
    if !(u_dom0.is_finite() && u_dom1.is_finite() && v_dom0.is_finite() && v_dom1.is_finite() && u_dom0 < u_dom1 && v_dom0 < v_dom1) {
        return OffsetUvRegion::Unknown;
    }
    let domain = [u_dom0, u_dom1, v_dom0, v_dom1];
    let clamped_trim = match trim_uv {
        None => None,
        Some(b) => match intersect_strict_uv_box(domain, b) {
            Some(ct) => Some(ct),
            None => return OffsetUvRegion::Unknown,
        },
    };
    if ext.points.is_empty() && ext.walks.is_empty() {
        return match clamped_trim {
            Some(uv_box) => OffsetUvRegion::Bounded { uv_box, loops: None },
            None => OffsetUvRegion::WholeSurface,
        };
    }
    if composed {
        // `ext` lies on an outer composed offset, not on `S + d n`: use `trim_uv` if present,
        // otherwise keep `main`'s path rather than inverting against the wrong offset distance.
        return match clamped_trim {
            Some(uv_box) => OffsetUvRegion::Bounded { uv_box, loops: None },
            None => OffsetUvRegion::Unknown,
        };
    }
    let [su0, su1, sv0, sv1] = clamped_trim.unwrap_or(domain);
    let Some(eval) = solidcore_convert::surface(s).ok().and_then(|es| solidcore::eval::SurfaceEval::new(&es).ok()) else {
        return OffsetUvRegion::Unknown;
    };
    let ksurf = KernelSurface::from(BSplineSurface::from_nurb(base.clone(), false));
    let mut offset_seeds: Option<(usize, usize, Vec<([f64; 2], solidcore::math::Vec3)>)> = None;
    let search = Extent2d::from_bounds(su0, sv0, su1, sv1);
    let opts = DropPointOptions { want_solutions: true, ..DropPointOptions::default() };
    let hu = 1e-6 * (su1 - su0).max(1.0);
    let hv = 1e-6 * (sv1 - sv0).max(1.0);

    let eval_offset = |u: f64, v: f64| -> Option<solidcore::math::Vec3> {
        let (pt, su, sv) = eval.derivs(u, v)?;
        let n = su.cross(sv).unitize().ok()?;
        let q = pt + n * d;
        (q.x.is_finite() && q.y.is_finite() && q.z.is_finite()).then_some(q)
    };

    // Damped Gauss-Newton polish on `F(u, v) = S(u, v) + d n(u, v) - target` inside `[su0, su1] x
    // [sv0, sv1]`. Returns the polished `(residual, [u, v])`.
    let polish_offset = |seed: [f64; 2], target: solidcore::math::Vec3| -> Option<(f64, [f64; 2])> {
        let mut u = seed[0].max(su0).min(su1);
        let mut v = seed[1].max(sv0).min(sv1);
        let mut q = eval_offset(u, v)?;
        let mut err2 = (q - target).length_squared();
        if !err2.is_finite() {
            return None;
        }
        let target_err2 = (tol * 0.25) * (tol * 0.25);
        for _ in 0..16 {
            if err2 <= target_err2 {
                break;
            }
            let u_lo_s = (u - hu).max(su0);
            let u_hi_s = (u + hu).min(su1);
            let v_lo_s = (v - hv).max(sv0);
            let v_hi_s = (v + hv).min(sv1);
            let du_span = u_hi_s - u_lo_s;
            let dv_span = v_hi_s - v_lo_s;
            if !(du_span > 0.0 && dv_span > 0.0) {
                break;
            }
            let (Some(qu0), Some(qu1), Some(qv0), Some(qv1)) =
                (eval_offset(u_lo_s, v), eval_offset(u_hi_s, v), eval_offset(u, v_lo_s), eval_offset(u, v_hi_s))
            else {
                break;
            };
            let fu = (qu1 - qu0) * (1.0 / du_span);
            let fv = (qv1 - qv0) * (1.0 / dv_span);
            let r = q - target;
            let a = fu.dot(fu);
            let b = fu.dot(fv);
            let c = fv.dot(fv);
            let damp = 1e-12 * (a + c).max(1.0);
            let (a, c) = (a + damp, c + damp);
            let det = a * c - b * b;
            if !(det > 1e-30 && det.is_finite()) {
                break;
            }
            let rhs0 = -fu.dot(r);
            let rhs1 = -fv.dot(r);
            let du = (c * rhs0 - b * rhs1) / det;
            let dv = (-b * rhs0 + a * rhs1) / det;
            if !(du.is_finite() && dv.is_finite()) {
                break;
            }
            let mut alpha = 1.0_f64;
            let mut improved = false;
            for _ in 0..8 {
                let nu = (u + alpha * du).max(su0).min(su1);
                let nv = (v + alpha * dv).max(sv0).min(sv1);
                if let Some(nq) = eval_offset(nu, nv) {
                    let nerr2 = (nq - target).length_squared();
                    if nerr2.is_finite() && nerr2 < err2 {
                        u = nu;
                        v = nv;
                        q = nq;
                        err2 = nerr2;
                        improved = true;
                        break;
                    }
                }
                alpha *= 0.5;
            }
            if !improved {
                break;
            }
        }
        Some((err2.sqrt(), [u, v]))
    };

    let pick_best = |target: solidcore::math::Vec3, drop: &solidcore::surface::surface::p5::DropPoint<NoObject>| -> Option<(f64, [f64; 2])> {
        let mut best: Option<(f64, f64, [f64; 2])> = None;
        let mut consider = |u: f64, v: f64, sol_val: f64| {
            if !(u.is_finite() && v.is_finite() && u >= su0 - 1e-12 && u <= su1 + 1e-12 && v >= sv0 - 1e-12 && v <= sv1 + 1e-12) {
                return;
            }
            let u = u.max(su0).min(su1);
            let v = v.max(sv0).min(sv1);
            let Some(q) = eval_offset(u, v) else {
                return;
            };
            let residual = (q - target).length();
            if !residual.is_finite() {
                return;
            }
            let better = match best {
                None => true,
                Some((br, bs, _)) => residual < br - 1e-12 || ((residual - br).abs() <= 1e-12 && sol_val < bs),
            };
            if better {
                best = Some((residual, sol_val, [u, v]));
            }
        };
        if drop.success {
            consider(drop.result_uv.x, drop.result_uv.y, drop.gap);
        }
        for sol in drop.solutions.as_slice() {
            if let (Ok(u), Ok(v)) = (sol.start.param(0), sol.start.param(1)) {
                consider(u, v, sol.start.solution_value);
            }
        }
        best.map(|(r, _, uv)| (r, uv))
    };

    let mut invert = |pt: Vec3, hint: Option<[f64; 2]>| -> Option<[f64; 2]> {
        let p3 = Point3::new(pt.x, pt.y, pt.z);
        let target = solidcore::math::Vec3::new(pt.x, pt.y, pt.z);
        // 1. Continue along the current loop branch when a neighbouring UV is known.
        if let Some(h) = hint
            && let Some((r, uv)) = polish_offset(h, target)
            && r <= tol
        {
            return Some(uv);
        }
        // 2. Fast drop onto the base spline; accept only when `S + d n` hits `pt` within `tol`.
        if let Ok(drop) = ksurf.drop_point::<NoObject>(kernel, p3, &search, &opts)
            && drop.success
            && let Some((residual, uv)) = pick_best(target, &drop)
        {
            if residual <= tol {
                return Some(uv);
            }
            if let Some((pr, puv)) = polish_offset(uv, target)
                && pr <= tol
            {
                return Some(puv);
            }
        }
        // 3. When `|d|` exceeds a bend elsewhere on the base spline (or across a folded arch), the
        // closest point on the base can land off the face; polish from the lowest grid local minima
        // of `|S + d n - pt|` (one per sheet/branch) and accept only when `S + d n` hits within `tol`.
        let (nu, nv, seeds) = offset_seeds.get_or_insert_with(|| {
            let nu = (base.cpts().len() * 4).clamp(16, 64);
            let nv = (cols * 4).clamp(8, 64);
            let mut out = Vec::new();
            for i in 0..=nu {
                let u = su0 + (su1 - su0) * (i as f64) / (nu as f64);
                for j in 0..=nv {
                    let v = sv0 + (sv1 - sv0) * (j as f64) / (nv as f64);
                    let q = eval_offset(u, v).unwrap_or(solidcore::math::Vec3::new(f64::NAN, f64::NAN, f64::NAN));
                    out.push(([u, v], q));
                }
            }
            (nu, nv, out)
        });
        let (nu, nv) = (*nu, *nv);
        let stride = nv + 1;
        let d2_at = |i: usize, j: usize| -> f64 {
            seeds
                .get(i * stride + j)
                .map(|&(_, q)| {
                    let v = (q - target).length_squared();
                    if v.is_finite() { v } else { f64::INFINITY }
                })
                .unwrap_or(f64::INFINITY)
        };
        let mut local_mins: [Option<(f64, [f64; 2])>; 4] = [None; 4];
        let mut global_near: [Option<(f64, [f64; 2])>; 4] = [None; 4];
        let push_top = |arr: &mut [Option<(f64, [f64; 2])>; 4], mut cand: (f64, [f64; 2])| {
            for slot in arr {
                match slot {
                    None => {
                        *slot = Some(cand);
                        break;
                    }
                    Some(prev) if cand.0 < prev.0 => {
                        std::mem::swap(prev, &mut cand);
                    }
                    _ => {}
                }
            }
        };
        for i in 0..=nu {
            for j in 0..=nv {
                let d2 = d2_at(i, j);
                if !d2.is_finite() {
                    continue;
                }
                let Some(&(uv, _)) = seeds.get(i * stride + j) else {
                    continue;
                };
                push_top(&mut global_near, (d2, uv));
                let is_local_min = (i == 0 || d2 <= d2_at(i - 1, j))
                    && (i == nu || d2 <= d2_at(i + 1, j))
                    && (j == 0 || d2 <= d2_at(i, j - 1))
                    && (j == nv || d2 <= d2_at(i, j + 1));
                if is_local_min {
                    push_top(&mut local_mins, (d2, uv));
                }
            }
        }
        for seed in local_mins.into_iter().chain(global_near).flatten() {
            if let Some((r, uv)) = polish_offset(seed.1, target)
                && r <= tol
            {
                return Some(uv);
            }
        }
        None
    };

    let (mut u_lo, mut u_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut v_lo, mut v_hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut record_uv = |[u, v]: [f64; 2]| {
        u_lo = u_lo.min(u);
        u_hi = u_hi.max(u);
        v_lo = v_lo.min(v);
        v_hi = v_hi.max(v);
    };

    if refine_curves && !ext.walks.is_empty() && !ext.curves.is_empty() && ext.seam.is_empty() {
        const WALK_CURVE_STEPS: usize = 32;
        const MAX_DEPTH: usize = 12;
        const MAX_EDGE_PTS: usize = 32_768;
        let chord_tol = (tol * 0.1).clamp(1e-6, 1e-5);
        let uv_tol = 1e-6 * (su1 - su0).max(sv1 - sv0).max(1.0);
        let uv_tol2 = uv_tol * uv_tol;
        let match_eps = (tol * 0.1).max(1e-7);
        let end_eps = tol.max(1e-4);

        // Precompute `(eval, [lo, hi], key_samples)` for each non-line curve in `ext.curves` so
        // 32-step curved edge spans in `ext.walks` can be matched (forward or reversed, including
        // closed full circles) and adaptively subdivided from their exact curves.
        let mut curved_edges: Vec<(CurveEval, [f64; 2], [Vec3; 5])> = Vec::new();
        for (curve, [lo, hi]) in &ext.curves {
            let (lo, hi) = (*lo, *hi);
            if matches!(curve, BCurve::Line { .. }) {
                continue;
            }
            let Ok(ceval) = CurveEval::new(curve) else {
                continue;
            };
            let at_step = |k: usize| ceval.point(lo + (hi - lo) * (k as f64) / (WALK_CURVE_STEPS as f64));
            let (Some(p0), Some(p1), Some(pm), Some(p31), Some(p32)) =
                (at_step(0), at_step(1), at_step(WALK_CURVE_STEPS / 2), at_step(WALK_CURVE_STEPS - 1), at_step(WALK_CURVE_STEPS))
            else {
                continue;
            };
            curved_edges.push((ceval, [lo, hi], [p0, p1, pm, p31, p32]));
        }

        let mut uv_loops = Vec::new();
        for walk in &ext.walks {
            let mut poly = Vec::new();
            let mut prev: Option<[f64; 2]> = None;
            let mut i = 0usize;
            while i < walk.len() {
                let matched = if i + WALK_CURVE_STEPS < walk.len() {
                    let (w0, w1, wm, w31, w32) = (
                        walk.get(i).copied(),
                        walk.get(i + 1).copied(),
                        walk.get(i + WALK_CURVE_STEPS / 2).copied(),
                        walk.get(i + WALK_CURVE_STEPS - 1).copied(),
                        walk.get(i + WALK_CURVE_STEPS).copied(),
                    );
                    if let (Some(w0), Some(w1), Some(wm), Some(w31), Some(w32)) = (w0, w1, wm, w31, w32) {
                        curved_edges.iter().find_map(|(ceval, interval, ks)| {
                            let fwd = w0.dist(ks[0]) <= match_eps
                                && w1.dist(ks[1]) <= match_eps
                                && wm.dist(ks[2]) <= match_eps
                                && w31.dist(ks[3]) <= match_eps
                                && w32.dist(ks[4]) <= end_eps;
                            if fwd {
                                return Some((ceval, *interval, true));
                            }
                            let rev = w0.dist(ks[4]) <= match_eps
                                && w1.dist(ks[3]) <= match_eps
                                && wm.dist(ks[2]) <= match_eps
                                && w31.dist(ks[1]) <= match_eps
                                && w32.dist(ks[0]) <= end_eps;
                            rev.then_some((ceval, *interval, false))
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some((ceval, [lo, hi], forward)) = matched {
                    let (t_start, t_end) = if forward { (lo, hi) } else { (hi, lo) };
                    let mut segs: Vec<(f64, Vec3, [f64; 2])> = Vec::new();
                    for k in 0..=WALK_CURVE_STEPS {
                        let s = k as f64 / WALK_CURVE_STEPS as f64;
                        let t = t_start + (t_end - t_start) * s;
                        let pt = ceval.point(t).or_else(|| walk.get(i + k).copied());
                        let Some(pt) = pt else {
                            return OffsetUvRegion::Unknown;
                        };
                        let uv = invert(pt, prev).or_else(|| walk.get(i + k).copied().and_then(|wp| invert(wp, prev)));
                        let Some(uv) = uv else {
                            return OffsetUvRegion::Unknown;
                        };
                        prev = Some(uv);
                        segs.push((t, pt, uv));
                    }
                    let mut stack: Vec<(f64, Vec3, [f64; 2], f64, Vec3, [f64; 2], usize)> = Vec::new();
                    for pair in segs.windows(2).rev() {
                        let [a, b] = *pair else { continue };
                        stack.push((a.0, a.1, a.2, b.0, b.1, b.2, 0));
                    }
                    let mut edge_pts = 0usize;
                    while let Some((t0, p0, uv0, t1, p1, uv1, depth)) = stack.pop() {
                        let tm = 0.5 * (t0 + t1);
                        let Some(pm) = ceval.point(tm) else {
                            return OffsetUvRegion::Unknown;
                        };
                        let hint = [0.5 * (uv0[0] + uv1[0]), 0.5 * (uv0[1] + uv1[1])];
                        let Some(uvm) = invert(pm, Some(hint)) else {
                            // Midpoint lies off-surface past `tol` (e.g. a real file's edge
                            // curve slightly outside stated uncertainty): refinement cannot
                            // certify the true boundary here, so do not refuse.
                            return OffsetUvRegion::Unknown;
                        };
                        let dev3 = dist_to_segment_3d(pm, p0, p1);
                        let dev2 = dist2_to_segment_2d(uvm[0], uvm[1], uv0, uv1);
                        if dev3 > chord_tol || dev2 > uv_tol2 {
                            if depth < MAX_DEPTH && edge_pts < MAX_EDGE_PTS {
                                stack.push((tm, pm, uvm, t1, p1, uv1, depth + 1));
                                stack.push((t0, p0, uv0, tm, pm, uvm, depth + 1));
                            } else {
                                // Budget exhausted before every chord reached tolerance:
                                // refinement is incomplete, so do not refuse.
                                return OffsetUvRegion::Unknown;
                            }
                        } else {
                            record_uv(uv0);
                            poly.push(uv0);
                            edge_pts += 1;
                        }
                    }
                    i += WALK_CURVE_STEPS;
                } else {
                    let Some(&pt) = walk.get(i) else { break };
                    let Some(uv) = invert(pt, prev) else {
                        return OffsetUvRegion::Unknown;
                    };
                    prev = Some(uv);
                    record_uv(uv);
                    poly.push(uv);
                    i += 1;
                }
            }
            if let (Some(&first), Some(&last)) = (poly.first(), poly.last()) {
                let du = first[0] - last[0];
                let dv = first[1] - last[1];
                if du * du + dv * dv > 1e-24 {
                    poly.push(first);
                }
            }
            if poly.len() < 4 {
                return OffsetUvRegion::Unknown;
            }
            uv_loops.push(poly);
        }
        let Some(uv_box) = intersect_strict_uv_box([su0, su1, sv0, sv1], [u_lo, u_hi, v_lo, v_hi]) else {
            return OffsetUvRegion::Unknown;
        };
        let loops = UvLoopRegion::new(uv_loops, uv_box);
        return OffsetUvRegion::Bounded { uv_box, loops };
    }

    if !ext.walks.is_empty() && ext.seam.is_empty() {
        let mut uv_loops = Vec::new();
        for walk in &ext.walks {
            let mut poly = Vec::new();
            let mut prev: Option<[f64; 2]> = None;
            for &pt in walk {
                let Some(uv) = invert(pt, prev) else {
                    return OffsetUvRegion::Unknown;
                };
                prev = Some(uv);
                record_uv(uv);
                poly.push(uv);
            }
            if let (Some(&first), Some(&last)) = (poly.first(), poly.last()) {
                let du = first[0] - last[0];
                let dv = first[1] - last[1];
                if du * du + dv * dv > 1e-24 {
                    poly.push(first);
                }
            }
            if poly.len() < 4 {
                return OffsetUvRegion::Unknown;
            }
            uv_loops.push(poly);
        }
        let Some(uv_box) = intersect_strict_uv_box([su0, su1, sv0, sv1], [u_lo, u_hi, v_lo, v_hi]) else {
            return OffsetUvRegion::Unknown;
        };
        let loops = UvLoopRegion::new(uv_loops, uv_box);
        return OffsetUvRegion::Bounded { uv_box, loops };
    }

    for &pt in &ext.points {
        let Some(uv) = invert(pt, None) else {
            return OffsetUvRegion::Unknown;
        };
        record_uv(uv);
    }
    match intersect_strict_uv_box([su0, su1, sv0, sv1], [u_lo, u_hi, v_lo, v_hi]) {
        Some(uv_box) => OffsetUvRegion::Bounded { uv_box, loops: None },
        None => OffsetUvRegion::Unknown,
    }
}

/// A spline (a B-spline, or a sweep read as one) moved `d` along its natural normal
/// `S_u × S_v`, STEP's surface normal: certified regular first over the region the face uses
/// so an offset past the base's curvature there is refused rather than returned folded (#33611),
/// while a tight bend outside the face does not refuse a regular face, then the kernel's
/// certified bicubic offset of it over the spline's own (u, v), so the file's pcurves stay on it.
/// Taken only where its certified bound from the exact offset is within `tol`, the file's
/// distance uncertainty (#15527).
fn spline_offset(s: &BSurface, d: f64, tol: f64, ext: &Extent, trim_uv: Option<[f64; 4]>, composed: bool) -> R<BSurface> {
    use solidcore::nurbs::math::{CPoint, NOW};
    use solidcore::nurbs::srf_basic::Surface as Nurb;
    use solidcore::offset::construction::sheets::{Regularity, certify_regular, certify_regular_on, least_wall, least_wall_on};
    if d == 0.0 {
        return Ok(s.clone());
    }
    let (u_knots, v_knots, net) = match s {
        BSurface::Spline { u_knots, v_knots, points } => {
            (u_knots, v_knots, points.iter().map(|r| r.iter().map(|p| CPoint::new(p[0], p[1], p[2], NOW)).collect::<Vec<_>>()).collect::<Vec<_>>())
        }
        BSurface::RationalSpline { u_knots, v_knots, homogeneous } => (
            u_knots,
            v_knots,
            homogeneous.iter().map(|r| r.iter().map(|h| CPoint::new(h[0], h[1], h[2], h[3])).collect::<Vec<_>>()).collect::<Vec<_>>(),
        ),
        _ => return Err("an offset of a surface that is not a spline".into()),
    };
    // Degrees from the counts: knots = points + degree + 1 along each parameter.
    let rows = net.len();
    let cols = net.first().map_or(0, Vec::len);
    let degree =
        |knots: &[f64], count: usize| knots.len().checked_sub(count + 1).filter(|p| *p >= 1).ok_or("a spline whose knots do not match its points");
    let (p, q) = (degree(u_knots, rows)?, degree(v_knots, cols)?);
    let base = Nurb::new(net, p, q, u_knots.clone(), v_knots.clone()).map_err(|e| format!("an offset spline: {e}"))?;
    let kernel = solidcore::kernel::Kernel::default();
    let check_bounded = |uv_box: [f64; 4], loops: &Option<UvLoopRegion>| -> Result<(), &'static str> {
        // A check that fails has found no fold: the offset below then decides alone.
        let reg = match loops {
            Some(region) => certify_regular_on(&kernel, &base, d, Some(uv_box), region, None),
            None => certify_regular(&kernel, &base, d, Some(uv_box)),
        };
        match reg {
            Ok(Regularity::Regular) | Err(_) => Ok(()),
            Ok(Regularity::Folds { .. }) => Err("an offset spline that folds past its curvature"),
            Ok(Regularity::NotCertified) => {
                let wall = match loops {
                    Some(region) => least_wall_on(&kernel, &base, d, Some(uv_box), region),
                    None => least_wall(&kernel, &base, d, Some(uv_box)),
                };
                if let Ok(Some(largest)) = wall
                    && largest <= d.abs() + tol
                {
                    return Err("an offset spline that collapses or folds past its curvature");
                }
                Ok(())
            }
        }
    };
    match offset_face_uv_region(&kernel, s, &base, p, q, d, tol, ext, trim_uv, composed, false) {
        OffsetUvRegion::Bounded { uv_box, loops } => {
            if let Err(msg) = check_bounded(uv_box, &loops) {
                // Before refusing, if curved boundaries were only sampled coarsely (32 chords per
                // edge), refine them adaptively from `ext.curves` so a chord dipping slightly into
                // a hole beside a fold does not cause a false refusal. If refinement cannot finish
                // every chord down to tolerance (point/depth limit or an off-surface midpoint),
                // `offset_face_uv_region` returns `Unknown` and we defer to `certified_offset`
                // rather than refusing on a coarse chord.
                let refined_ok = !ext.curves.is_empty()
                    && ext.seam.is_empty()
                    && !composed
                    && match offset_face_uv_region(&kernel, s, &base, p, q, d, tol, ext, trim_uv, composed, true) {
                        OffsetUvRegion::Bounded { uv_box: rbox, loops: rloops } => check_bounded(rbox, &rloops).is_ok(),
                        OffsetUvRegion::Unknown => true,
                        OffsetUvRegion::WholeSurface => false,
                    };
                if !refined_ok {
                    return Err(msg.into());
                }
            }
        }
        OffsetUvRegion::WholeSurface => match certify_regular(&kernel, &base, d, None) {
            Ok(Regularity::Regular) | Err(_) => {}
            Ok(Regularity::Folds { .. }) => {
                return Err("an offset spline that folds past its curvature".into());
            }
            Ok(Regularity::NotCertified) => {
                if let Ok(Some(largest)) = least_wall(&kernel, &base, d, None)
                    && largest <= d.abs() + tol
                {
                    return Err("an offset spline that collapses or folds past its curvature".into());
                }
            }
        },
        OffsetUvRegion::Unknown => {}
    }
    let made = solidcore::offset::construction::sheets::certified_offset(&kernel, &base, d, tol)
        .map_err(|e| unsupported(format!("an OFFSET_SURFACE of a spline the kernel cannot offset within the file's tolerance: {e}")))?;
    if !(made.bound <= tol) {
        return Err(unsupported(format!("an OFFSET_SURFACE of a spline whose offset is certified only within {:.3e}", made.bound)));
    }
    let g = made.surface;
    let (u_knots, v_knots) = (g.u_knots().to_vec(), g.v_knots().to_vec());
    let cpts = g.cpts();
    Ok(if g.is_rational() {
        BSurface::RationalSpline { u_knots, v_knots, homogeneous: cpts.iter().map(|r| r.iter().map(|c| [c.x, c.y, c.z, c.w]).collect()).collect() }
    } else {
        BSurface::Spline { u_knots, v_knots, points: cpts.iter().map(|r| r.iter().map(|c| [c.x, c.y, c.z]).collect()).collect() }
    })
}

/// A face's surface as a schema surface, and whether the record's natural normal is opposite
/// STEP's surface normal (an extruded circle or revolved circle read as a cylinder or torus,
/// whose natural normals point away from their axes); `ext` bounds swept surfaces' profiles,
/// and a cone that stays within `tol` (the file's distance uncertainty) of its limit plane, or
/// of its cylinder, over `ext` is read as that — the cylinder reading only when
/// `cone_simplification` is set: a file read from STEP sets it, a record read back does not
/// (#33823).
pub(super) fn map_surface(s: &Surface, ext: &Extent, tol: f64, cone_simplification: bool) -> R<(BSurface, bool)> {
    let mut reversed = false;
    // The face's own surface: nothing composes on top of it, so a cone may simplify here.
    let s = map_surface_in(s, ext, tol, 0, &mut reversed, true, false, cone_simplification, None)?;
    Ok((s, reversed))
}

/// The assembly's format-neutral surfaces ([`SweptSurface`], [`crate::assembly::Assembly::swept_surface`])
/// read by the code that reads STEP's: a linear sweep as a SURFACE_OF_LINEAR_EXTRUSION, a
/// revolution as a SURFACE_OF_REVOLUTION, a cone as a CONICAL_SURFACE, each through
/// [`map_surface`] (a spline profile, which STEP's needs no bounds for either, straight to the
/// surface it makes). The sweep's and revolution's own normals are STEP's (∂profile × the
/// vector; ∂angle × ∂profile), the cone's the record cone's: `true` where the record's natural
/// normal is opposite.
pub(crate) fn map_neutral(s: &SweptSurface, ext: &Extent, tol: f64, cone_simplification: bool) -> R<(BSurface, bool)> {
    let surface = match s {
        SweptSurface::LinearSweep { profile, direction } => {
            let d = v3(*direction);
            let (magnitude, unit) = (d.len(), d.normalized().ok_or("a linear sweep along no direction")?);
            match step_profile(profile)? {
                Some(c) => Surface::Extrusion { profile: Arc::new(c), direction: p3(unit), magnitude },
                None => return Ok((extruded(profile.clone(), d, ext)?, false)),
            }
        }
        SweptSurface::Revolution { profile, origin, axis } => {
            let k = v3(*axis).normalized().ok_or("a revolution about no direction")?;
            match step_profile(profile)? {
                Some(c) => Surface::Revolution { profile: Arc::new(c), axis: Axis1 { origin: *origin, direction: p3(k) } },
                None => return Ok((revolved(profile.clone(), v3(*origin), k), false)),
            }
        }
        SweptSurface::Cone { frame, radius, half_angle } => Surface::Cone { position: placement(frame)?, radius: *radius, semi_angle: *half_angle },
    };
    map_surface(&surface, ext, tol, cone_simplification)
}

/// The placement of a record frame: x its x axis, z its x × y.
fn placement(f: &Frame) -> R<Placement> {
    let (x, y) = (v3(f.x_axis), v3(f.y_axis));
    let z = x.cross(y).normalized().ok_or("a frame whose axes are parallel")?;
    let x = x.normalized().ok_or("a frame of no x axis")?;
    Ok(Placement { origin: f.origin, axis: p3(z), ref_direction: p3(x) })
}

/// A record profile as the STEP curve the swept code bounds by the face (a line, circle,
/// ellipse or polyline, with the record's parameter), or `None` for a spline, which is swept
/// whole.
fn step_profile(c: &BCurve) -> R<Option<Curve>> {
    Ok(Some(match c {
        BCurve::Line { start, end } => {
            let d = v3(*end) - v3(*start);
            let unit = d.normalized().ok_or("a line profile of no length")?;
            Curve::Line { origin: *start, direction: p3(unit), magnitude: d.len() }
        }
        BCurve::Circle { frame, radius } => Curve::Circle { position: placement(frame)?, radius: *radius },
        BCurve::Ellipse { frame, radii } => Curve::Ellipse { position: placement(frame)?, semi_axis_1: radii[0], semi_axis_2: radii[1] },
        BCurve::Polyline { points } => Curve::Polyline(points.clone()),
        BCurve::Spline { .. } | BCurve::RationalSpline { .. } => return Ok(None),
        BCurve::SurfaceIntersection { .. } => return Err(unsupported("an intersection curve as a profile")),
    }))
}

/// Samples a spline's angle round its circle is read at.
const CIRCLE_SAMPLES: usize = 64;

/// A rational B-spline that is exactly a circle or an arc of one, as that circle, its angle
/// running the way the spline runs and starting at the spline's start, and the angle the spline
/// sweeps (a full turn or more for one that closes); `None` for any other spline. The circle is
/// the one through the spline's points at the start and a third and two thirds of the way along
/// its parameter. The whole spline lies on it, proved on its control points, not at samples
/// ([`on_circle`]): to within 1e-9 of the spline's own size (its samples' spread, the same
/// wherever the spline lies) plus the rounding of deciding it. The angle it sweeps is read at
/// [`CIRCLE_SAMPLES`] + 1 samples a fraction of a turn apart. A non-finite sample, point or
/// weight refuses.
pub(crate) fn spline_circle(b: &crate::geom::BSplineCurve) -> Option<(Curve, f64)> {
    let weights = b.weights.as_ref()?;
    let (t0, t1) = b.domain()?;
    let at = |s: f64| b.point(t0 + (t1 - t0) * s).map(v3);
    let samples: Vec<Vec3> = (0..=CIRCLE_SAMPLES).map(|k| at(k as f64 / CIRCLE_SAMPLES as f64)).collect::<Option<_>>()?;
    let (a, m, c) = (at(0.0)?, at(1.0 / 3.0)?, at(2.0 / 3.0)?);
    let (ab, ac) = (m - a, c - a);
    let n = ab.cross(ac);
    let nn = n.dot(n);
    if !(nn > 0.0) {
        return None;
    }
    // The circumcentre of a, m and c.
    let centre = a + (n.cross(ab) * ac.dot(ac) + ac.cross(n) * ab.dot(ab)) * (0.5 / nn);
    let radius = (a - centre).len();
    let axis = n.normalized()?;
    let x = (a - centre).normalized()?;
    let y = axis.cross(x);
    // On the circle to 1e-9 of the spline's own size, its samples' spread, the same wherever it
    // lies; not of the circle's radius and centre: three points of a spline that is nearly
    // straight lie on a circle kilometres wide, 1e-9 of which is microns, and a sweep's straight
    // seam microns off any circle was taken for one, about 4 µm off its face (#21379). The
    // samples only measure the size; whether the spline is on the circle is proved on all of it.
    let inf = f64::INFINITY;
    let (mut lo, mut hi) = (Vec3 { x: inf, y: inf, z: inf }, Vec3 { x: -inf, y: -inf, z: -inf });
    for p in &samples {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return None;
        }
        lo = Vec3 { x: lo.x.min(p.x), y: lo.y.min(p.y), z: lo.z.min(p.z) };
        hi = Vec3 { x: hi.x.max(p.x), y: hi.y.max(p.y), z: hi.z.max(p.z) };
    }
    if !on_circle(b, weights, centre, axis, radius, 1e-9 * (hi - lo).len()) {
        return None;
    }
    let (mut swept, mut last) = (0.0, 0.0);
    for p in samples {
        let d = p - centre;
        let angle = det::atan2(d.dot(y), d.dot(x));
        let step = (angle - last + PI).rem_euclid(TAU) - PI;
        // Samples a fraction of a turn apart: a step back is not this spline's way round.
        if !(step >= -1e-9) {
            return None;
        }
        swept += step;
        last = angle;
    }
    // The arc must bow out of its chord by more than 1e-6 of the spline's size. A spline that
    // straight lies within the proof's reach of a circle of almost any radius through three of
    // its points, so that circle is not the spline's: a straight 3 mm edge was read as an arc
    // of radius 8.8e8 mm, and its NURBS form's middle point, 1e9 mm out, made SMLib refuse the
    // face (#20805). Refused, the spline stays the file's spline, which it is exactly.
    let sagitta = 2.0 * radius * det::powi(det::sin(0.25 * swept.min(PI)), 2);
    if !(sagitta > 1e-6 * (hi - lo).len()) {
        return None;
    }
    Some((Curve::Circle { position: Placement { origin: p3(centre), axis: p3(axis), ref_direction: p3(x) }, radius }, swept))
}

/// Whether every point of the rational spline `b` (weights `weights`) lies within `reach` of the
/// circle of `centre`, unit `axis` and `radius`, plus the rounding of deciding it, proved on the
/// control points over the whole parameter range (`definitions-and-certificates.md` §7, "a check
/// at sample points proves nothing"):
/// - in the circle's plane: with positive weights each point of the spline is a convex
///   combination of its control points, so none is further from the plane than the furthest of
///   them; plus the rounding of that distance, γ_8 of the numbers it works on;
/// - on the circle's sphere: by [`solidcore::eval::sphere::curve_on_sphere`], which proves
///   `|H − C W|² − R² W²` on the Bézier pieces' Bernstein coefficients. A coefficient bound `F`
///   holds the spline within `F / (W² R)` of the sphere, and `W` is at least the least weight
///   `w_lo`, so its tolerance `rel_tol (R w_max)²` is set to hold it within `reach` (plus the
///   rounding of the homogeneous points, γ_3 of the largest control point, and of the
///   coefficients, which `curve_on_sphere` adds).
///
/// A weight that is not positive or a point that is not finite refuses.
fn on_circle(b: &crate::geom::BSplineCurve, weights: &[f64], centre: Vec3, axis: Vec3, radius: f64, reach: f64) -> bool {
    use solidcore::nurbs::math::gamma;
    if weights.len() != b.points.len() || !weights.iter().all(|w| w.is_finite() && *w > 0.0) {
        return false;
    }
    let (mut w_lo, mut w_hi, mut far) = (f64::INFINITY, 0.0f64, 0.0f64);
    for (p, w) in b.points.iter().zip(weights) {
        let p = v3(*p);
        let off = (p - centre).dot(axis).abs();
        if !(off <= reach + gamma(8) * (p.len() + centre.len())) {
            return false;
        }
        (w_lo, w_hi, far) = (w_lo.min(*w), w_hi.max(*w), far.max(p.len()));
    }
    let mut knots = Vec::new();
    for (k, m) in b.knots.iter().zip(&b.multiplicities) {
        knots.extend(std::iter::repeat_n(*k, *m));
    }
    let homogeneous = b.points.iter().zip(weights).map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w]).collect();
    // The certificate takes clamped knots: an unclamped spline (a circle written periodically,
    // its end knots single) is the same spline over its domain clamped there, exactly
    // (tangency-labs/solidcore#3401).
    let Ok((knots, homogeneous)) = crate::assembly::clamped(b.degree, knots, homogeneous) else { return false };
    let curve = solidcore::eval::Curve::RationalSpline { knots, homogeneous };
    let within = reach + gamma(3) * far * (w_hi / w_lo);
    let rel_tol = within / radius * (w_lo / w_hi) * (w_lo / w_hi);
    rel_tol.is_finite() && solidcore::eval::sphere::curve_on_sphere(&curve, p3(centre), radius, rel_tol).is_ok()
}

/// An extruded circle along its axis is a cylinder; a circle in a plane through the axis,
/// revolved, a ring torus. `None` for anything else.
fn canonical(s: &Surface, reversed: &mut bool) -> Option<BSurface> {
    let c = match s {
        Surface::Extrusion { profile, .. } | Surface::Revolution { profile, .. } => basis(profile).ok()?,
        _ => return None,
    };
    // A rational spline that is exactly a circle (an exporter's NURBS circle) is that circle.
    let fitted;
    let c = match c {
        Curve::BSpline(b) => {
            fitted = spline_circle(b)?.0;
            &fitted
        }
        c => c,
    };
    let Curve::Circle { position, radius } = c else { return None };
    let n = v3(position.axis);
    match s {
        Surface::Extrusion { direction, .. } => {
            let d = v3(*direction);
            if d.cross(n).len() > 1e-12 {
                return None;
            }
            // STEP's normal is the profile's tangent × the vector: out of the axis when the
            // vector runs along the circle's axis.
            *reversed ^= d.dot(n) < 0.0;
            Some(BSurface::Cylinder { frame: frame(position), radius: *radius })
        }
        Surface::Revolution { axis, .. } => {
            let (o, k) = (v3(axis.origin), v3(axis.direction).normalized()?);
            let centre = v3(position.origin);
            let scale = 1.0 + (centre - o).len() + radius;
            if n.dot(k).abs() > 1e-12 || (centre - o).dot(n).abs() > 1e-12 * scale {
                return None;
            }
            let foot = o + k * (centre - o).dot(k);
            let big = (centre - foot).len();
            if !(big > *radius * (1.0 + 1e-9)) {
                return None;
            }
            let x = (centre - foot).normalized()?;
            // STEP's normal at the circle's angle 0: ∂angle × ∂profile; the torus's points out
            // of the tube.
            let (cx, cy) = (v3(position.ref_direction), v3(position.y()));
            let at = centre + cx * *radius;
            let step_normal = k.cross(at - o).cross(cy * *radius);
            *reversed ^= step_normal.dot(cx) < 0.0;
            Some(BSurface::Torus {
                frame: solidcore_record::brep::Frame { origin: p3(foot), x_axis: p3(x), y_axis: p3(k.cross(x)) },
                major_radius: big,
                minor_radius: *radius,
                tube_start: 0.0,
            })
        }
        _ => None,
    }
}

/// A half circle turned about the axis both its ends lie on, as the sphere it is, for a face whose
/// bounds stay clear of the sphere's poles, and whether the sphere's natural normal, outward, is
/// opposite STEP's (∂angle × ∂profile). A face like that has no seam of its own: openings beside
/// the axis are all that bounds it, and what they leave of a sphere is known
/// ([`crate::assembly::Assembly::complete_outsides`]), where the profile's meridians from pole to
/// pole had nothing to start from and the face came in as the inside of its openings.
///
/// `None` for anything else, which is read as the revolution it is: a face that reaches a pole (its
/// seam runs from one to the other), a whole circle, which covers the ball twice, once each way
/// round, and a profile trimmed against its circle's direction.
pub(super) fn turned_ball(s: &Surface, ext: &Extent, tol: f64) -> Option<(BSurface, bool)> {
    let Surface::Revolution { profile, axis } = s else { return None };
    let Curve::Trimmed { basis, sense: true, .. } = &**profile else { return None };
    let Curve::Circle { position, radius } = &**basis else { return None };
    let (lo, hi) = trimmed_range(profile)?;
    if (hi - lo - PI).abs() > 1e-6 {
        return None;
    }
    let (o, k) = (v3(axis.origin), v3(axis.direction).normalized()?);
    let centre = v3(position.origin);
    let ends = [v3(basis.point(lo)?), v3(basis.point(hi)?)];
    // On the axis to a billionth of the ball, and to the rounding of coordinates as large as the
    // ones subtracted: where along the axis its point was written does not matter otherwise. With
    // that rounding, which the distance measured can be short by, never more than half of `tol`:
    // half a turn on, the profile is off the ball by twice as much as its ends are off the axis.
    // Numbers too coarse to show that leave the revolution as it is.
    let rounding = 16.0 * f64::EPSILON * (o.len() + centre.len() + radius);
    let on_axis = |p: Vec3| {
        let d = p - o;
        let off = (d - k * d.dot(k)).len();
        off <= 1e-9 * radius + rounding && off + rounding <= 0.5 * tol
    };
    if !(on_axis(centre) && ends.iter().all(|p| on_axis(*p))) {
        return None;
    }
    if ext.points.iter().any(|p| ends.iter().any(|pole| p.dist(*pole) <= tol)) {
        return None;
    }
    // From the centre to the profile's middle, square to the axis.
    let middle = v3(basis.point(0.5 * (lo + hi))?) - centre;
    let x = (middle - k * middle.dot(k)).normalized()?;
    let step_normal = k.cross(x).cross(v3(position.axis).cross(x));
    let frame = Frame { origin: position.origin, x_axis: p3(x), y_axis: p3(k.cross(x)) };
    Some((BSurface::Sphere { frame, radius: *radius }, step_normal.dot(x) < 0.0))
}

/// `composed` says the mapped surface is an OFFSET_SURFACE's basis, composed on top of it: a
/// cone basis is not simplified to its cylinder here, for the composed surface — not the basis —
/// is what must stay within `tol` of its cylinder, and the Offset branch tests the composed cone.
/// `cone_simplification` says the reading simplifies a cone within `tol` of its cylinder to that
/// cylinder at all: a file read from STEP does, a record read back keeps its stored surface
/// (#33823).
fn map_surface_in(
    s: &Surface,
    ext: &Extent,
    tol: f64,
    depth: usize,
    reversed: &mut bool,
    recognise_bspline: bool,
    composed: bool,
    cone_simplification: bool,
    trim_uv: Option<[f64; 4]>,
) -> R<BSurface> {
    if depth > MAX_NESTING {
        return Err("surfaces nested too deeply".into());
    }
    if let Some(c) = canonical(s, reversed) {
        return Ok(c);
    }
    Ok(match s {
        Surface::Plane { position } => BSurface::Plane { origin: position.origin, u_axis: position.ref_direction, v_axis: position.y() },
        Surface::Cylinder { position, radius } => BSurface::Cylinder { frame: frame(position), radius: *radius },
        Surface::Cone { position, radius, semi_angle } => {
            if let Some(plane) = flat_cone(position, *radius, *semi_angle, ext, tol, reversed) {
                return Ok(plane);
            }
            // A cone an offset composes on is not simplified here: the offset shifts the cone's
            // reference radius by d / cos a, so the composed surface — not this cone — is what
            // must stay within tol of its cylinder. The Offset branch tests the composed cone.
            if !composed
                && cone_simplification
                && let Some(cyl) = round_cone(position, *radius, *semi_angle, ext, tol, reversed)
            {
                return Ok(cyl);
            }
            if !(*radius >= 0.0) || semi_angle.abs() >= FRAC_PI_2 {
                return Err(unsupported(format!("a cone of radius {radius} and semi-angle {semi_angle}")));
            }
            // Not under an offset: near the apex the offset's boundary can lie past the basis's
            // apex, and does not say which nappe the basis is meant on.
            let position = if composed { *position } else { on_boundary_nappe(position, *radius, *semi_angle, ext) };
            BSurface::Cone { frame: frame(&position), radius_at_origin: *radius, half_angle: *semi_angle }
        }
        Surface::Sphere { position, radius } => BSurface::Sphere { frame: frame(position), radius: *radius },
        Surface::Torus { position, major_radius, minor_radius } => {
            if !(major_radius > minor_radius) {
                return torus_revolved(position, *major_radius, *minor_radius, ext);
            }
            BSurface::Torus { frame: frame(position), major_radius: *major_radius, minor_radius: *minor_radius, tube_start: 0.0 }
        }
        Surface::DegenerateTorus { position, major_radius, minor_radius, .. } => {
            return torus_revolved(position, *major_radius, *minor_radius, ext);
        }
        Surface::BSpline(b) => {
            let mapped = super::map_bspline_surface(b)?;
            if recognise_bspline && let Some((recognised, flip)) = crate::kernel::recognise_revolved_bspline(&mapped)? {
                *reversed ^= flip;
                recognised
            } else {
                mapped
            }
        }
        Surface::RectangularTrimmed { basis, u1, u2, v1, v2, u_sense, v_sense } => {
            let next_trim = intersect_uv_box(trim_uv, [*u1, *u2, *v1, *v2]);
            let b = map_surface_in(basis, ext, tol, depth + 1, reversed, recognise_bspline, composed, cone_simplification, next_trim)?;
            *reversed ^= *u_sense != *v_sense;
            b
        }
        Surface::Revolution { profile, axis } => revolution(profile, axis, ext)?,
        Surface::Extrusion { profile, direction, magnitude } => extrusion(profile, *direction, *magnitude, ext)?,
        Surface::Offset { basis, distance, .. } => {
            // Along STEP's normal: the record's, or its opposite. If a rational B-spline basis
            // recognised as `PlacedRevolution` is offset by a non-zero distance, fall back to
            // offsetting the original B-spline so previously-supported offsets are never refused.
            // The basis is mapped composed: whatever it simplifies to, this offset composes on it.
            let offset_trim = bspline_trim_uv(basis, trim_uv);
            let mut rev = *reversed;
            let b = map_surface_in(basis, ext, tol, depth + 1, &mut rev, recognise_bspline, true, cone_simplification, trim_uv)?;
            let d = if rev { -*distance } else { *distance };
            if recognise_bspline && d != 0.0 && matches!(b, BSurface::PlacedRevolution { .. }) {
                let raw = map_surface_in(basis, ext, tol, depth + 1, reversed, false, true, cone_simplification, trim_uv)?;
                offset(raw, if *reversed { -*distance } else { *distance }, tol, ext, offset_trim, composed)?
            } else {
                *reversed = rev;
                let moved = offset(b, d, tol, ext, offset_trim, composed)?;
                // The composed surface is what must stay within tol of its cylinder, not the
                // basis: the offset shifted a cone's reference radius by d / cos a, which the
                // basis cone's taper over the face cannot see. An offset that is itself an
                // offset's basis is not simplified here either — an offset above it composes on
                // the result, so only the fully composed geometry is ever tested.
                if !composed
                    && cone_simplification
                    && let BSurface::Cone { frame, radius_at_origin, half_angle } = &moved
                    && let Ok(pos) = placement(frame)
                    && let Some(cyl) = round_cone(&pos, *radius_at_origin, *half_angle, ext, tol, reversed)
                {
                    return Ok(cyl);
                }
                moved
            }
        }
    })
}

/// A cone written for a plane (a semi-angle a whisker short of 90°, as exporters write one) as
/// that plane: the plane through the placement's origin across its axis, the cone's limit as
/// its angle opens to 90°. The cone's height above it is `(rho - radius) cot a` at parameter
/// radius `rho`, monotone in `rho` away from the apex: over the face it stays within the
/// heights of the boundary — each boundary curve's support bounding them between its samples —
/// and, should the face hold the axis, the apex's (`radius cot a`). `None` unless that deviation
/// is within `tol`. STEP's normal there is `-rho tan a` along the axis, so the record's (the
/// axis) is opposite STEP's where `rho tan a > 0`.
fn flat_cone(position: &Placement, radius: f64, semi_angle: f64, ext: &Extent, tol: f64, reversed: &mut bool) -> Option<BSurface> {
    let (o, k) = (v3(position.origin), v3(position.axis).normalized()?);
    let cot = det::cos(semi_angle) / det::sin(semi_angle);
    let mut deviation = (radius * cot).abs();
    let mut widest: Option<(f64, f64)> = None;
    for p in &ext.points {
        let d = *p - o;
        let h = d.dot(k);
        deviation = deviation.max(h.abs());
        let r = (d - k * h).len();
        if widest.is_none_or(|(w, _)| r > w) {
            widest = Some((r, h));
        }
    }
    for (c, interval) in &ext.curves {
        deviation = deviation.max(support_bound(c, *interval, &o, &k, 0));
    }
    let (_, h) = widest?;
    if !(deviation <= tol) {
        return None;
    }
    // The parameter radius at the widest boundary point (it keeps one sign off the apex).
    *reversed ^= (radius + h * det::tan(semi_angle)) * det::tan(semi_angle) > 0.0;
    Some(BSurface::Plane { origin: position.origin, u_axis: position.ref_direction, v_axis: position.y() })
}

/// A cone written as the cylinder it is within the file's tolerance (a semi-angle a rounding
/// error from zero, as a writer that rounds an axis-aligned face does) as that cylinder: the
/// cylinder of the same frame and radius. The cone's radius at height `v` over the origin is
/// `radius + v tan a`, so its radial deviation from that cylinder is `|v tan a|`. Over a face
/// that lies clear of the cone's apex — a band of two or more loops, or one loop that does not
/// wind round the axis — that deviation is largest at the boundary heights, which each boundary
/// curve's support bounds between its samples. A face of one loop whose bound winds round the
/// axis is a cap running to the apex, where the deviation is `radius` however small the angle,
/// so such a cap is kept as the cone it is (its pole seam needs the apex, which a cylinder has
/// none of). `None` unless the deviation is within `tol`. STEP's normal there is `radius + v tan a`
/// along the radial, the cylinder's along the same radial, so the record's is opposite STEP's
/// where `radius + v tan a < 0`. Only the reading of a file simplifies: a record read back keeps
/// the cone it is stored as (#33823).
fn round_cone(position: &Placement, radius: f64, semi_angle: f64, ext: &Extent, tol: f64, reversed: &mut bool) -> Option<BSurface> {
    let (o, k) = (v3(position.origin), v3(position.axis).normalized()?);
    let tan = det::tan(semi_angle);
    // A loop winding round the axis bounds a cap whose region reaches the apex, however the
    // file writes it (a bare circle, or a circle with its seam out to the apex and back); there
    // the deviation is the radius, so the cap is kept as the cone it is. A loop that does not
    // wind round the axis lies clear of the apex, its region within the boundary heights, and is
    // tested like a band. (#33823)
    if let [walk] = ext.walks.as_slice() {
        let mut turn = 0.0;
        let mut prev: Option<Vec3> = None;
        for p in walk {
            let d = *p - o;
            let w = d - k * d.dot(k);
            if let Some(q) = prev {
                turn += det::atan2(q.cross(w).dot(k), q.dot(w));
            }
            prev = Some(w);
        }
        if turn.abs() >= PI {
            return None;
        }
    }
    let mut deviation: f64 = 0.0;
    let mut widest: Option<(f64, f64)> = None;
    for p in &ext.points {
        let d = *p - o;
        let h = d.dot(k);
        deviation = deviation.max((h * tan).abs());
        let r = (d - k * h).len();
        if widest.is_none_or(|(w, _)| r > w) {
            widest = Some((r, h));
        }
    }
    for (c, interval) in &ext.curves {
        deviation = deviation.max(support_bound(c, *interval, &o, &k, 0) * tan.abs());
    }
    let (_, h) = widest?;
    if !(deviation <= tol) {
        return None;
    }
    *reversed ^= (radius + h * tan) < 0.0;
    Some(BSurface::Cylinder { frame: frame(position), radius })
}

/// The placement of a cone with its face's boundary on the nappe the record's cone is read on.
/// STEP's cone is both nappes (ISO 10303-42: its radius `radius + v tan a` is negative past the
/// apex, `v` unbounded), the record's the one where that radius is positive: a boundary on the
/// other nappe projects onto the apex, so the face had no box and was left out (#35860). A cone
/// is its own point reflection through its apex, so there the placement is that reflection: the
/// origin `2 radius cot a` back along the axis, the axis and reference direction reversed, the
/// radius and semi-angle as they are. STEP's normal, `(radius + v tan a)(e - k tan a)` with `e`
/// the parameter's radial, points off the axis and to the same side along it on either
/// statement, so the face's sense stands. The nappe is the one its widest boundary point is on
/// (the parameter radius keeps one sign off the apex); a placement on it already is unchanged.
fn on_boundary_nappe(position: &Placement, radius: f64, semi_angle: f64, ext: &Extent) -> Placement {
    let as_is = *position;
    let (o, Some(k)) = (v3(position.origin), v3(position.axis).normalized()) else { return as_is };
    let tan = det::tan(semi_angle);
    let mut widest: Option<(f64, f64)> = None;
    for p in &ext.points {
        let d = *p - o;
        let h = d.dot(k);
        let r = (d - k * h).len();
        if widest.is_none_or(|(w, _)| r > w) {
            widest = Some((r, h));
        }
    }
    let reflected = o - k * (2.0 * radius / tan);
    if !widest.is_some_and(|(_, h)| radius + h * tan < 0.0) || !p3(reflected).iter().all(|c| c.is_finite()) {
        return as_is;
    }
    Placement { origin: p3(reflected), axis: position.axis.map(|x| -x), ref_direction: position.ref_direction.map(|x| -x) }
}

/// How deeply an intersection curve's leaders are followed for a height bound before the bound
/// is unbounded: a leader is a polyline or a spline, so one level is what producers write, and
/// the rest is defence against a file nesting them.
const LEADER_DEPTH: usize = 8;

/// A bound on `|(p − o)·k|` for every point `p` of the record curve `c`: each kind's support in
/// the direction `k`, which bounds an edge's heights between samples — nine points per edge miss
/// a curve's height peak, and a cone read as its cylinder or plane must stay within tolerance
/// over the whole boundary. A line is exact at its interval's two ends; a circle's or ellipse's
/// is its centre's height plus its in-plane spread about `k`, an arc's within it; a polyline's or
/// spline's is its control points', the curve lying in their convex hull; a rational spline's
/// needs every weight positive; an intersection curve's is its leader's plus its tolerance,
/// nested to [`LEADER_DEPTH`]. An edge's parameter range only narrows a curve, so the whole
/// curve bounds the edge. Past that depth, or on a radius or weight that is not physical, the
/// bound is `f64::MAX`: the cone is kept rather than simplified, the safe side — and `f64::MAX`
/// times a zero taper is zero, not NaN, so a zero-angle cone still reads as the cylinder it is.
fn support_bound(c: &BCurve, interval: [f64; 2], o: &Vec3, k: &Vec3, depth: usize) -> f64 {
    let at = |p: Vec3| -> f64 { (p - *o).dot(*k).abs() };
    match c {
        BCurve::Line { start, end } => {
            let (s, e) = (v3(*start), v3(*end));
            let [lo, hi] = interval;
            at(s + (e - s) * lo).max(at(s + (e - s) * hi))
        }
        BCurve::Circle { frame, radius } => {
            if !radius.is_finite() || *radius < 0.0 {
                return f64::MAX;
            }
            let (x, y) = (v3(frame.x_axis), v3(frame.y_axis));
            let (xk, yk) = (x.dot(*k), y.dot(*k));
            at(v3(frame.origin)) + *radius * det::sqrt(xk * xk + yk * yk)
        }
        BCurve::Ellipse { frame, radii } => {
            let [r0, r1] = *radii;
            let (x, y) = (v3(frame.x_axis), v3(frame.y_axis));
            let (xk, yk) = (r0 * x.dot(*k), r1 * y.dot(*k));
            at(v3(frame.origin)) + det::sqrt(xk * xk + yk * yk)
        }
        BCurve::Polyline { points } | BCurve::Spline { points, .. } => points.iter().map(|p| at(v3(*p))).fold(0.0, f64::max),
        BCurve::RationalSpline { homogeneous, .. } => {
            let mut bound: f64 = 0.0;
            for row in homogeneous {
                let &[xw, yw, zw, w] = row;
                if !(w > 0.0) || !w.is_finite() {
                    return f64::MAX;
                }
                bound = bound.max(at(v3([xw / w, yw / w, zw / w])));
            }
            bound
        }
        BCurve::SurfaceIntersection { leader, tolerance, .. } => {
            if depth >= LEADER_DEPTH || !tolerance.is_finite() || *tolerance < 0.0 {
                f64::MAX
            } else {
                support_bound(leader, interval, o, k, depth + 1) + tolerance
            }
        }
    }
}

/// The STEP parameters of `ps` and `pe` on a hyperbola or parabola.
pub(super) fn open_conic_params(c: &Curve, ps: P3, pe: P3) -> R<(f64, f64)> {
    match (planar_param(c, v3(ps)), planar_param(c, v3(pe))) {
        (Some(a), Some(b)) => Ok((a, b)),
        _ => Err("no parameter on the conic".into()),
    }
}
