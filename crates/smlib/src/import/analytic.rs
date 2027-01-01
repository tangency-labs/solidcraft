//! Revolutions and extruded circles as SMLib's analytic surfaces.
//!
//! A `placed_revolution` record holds a surface the way truck does (a profile turned about an
//! axis, then placed); SMLib has no such surface, but every one truck makes for a plane, cylinder, cone,
//! sphere or torus is one of those exactly: a line square to the axis, a line along it, a line in a plane through it, a
//! circle centred on it, a circle in a plane through it. A rational spline that is a circular arc
//! swept straight along its axis (truck's extruded circles) is a cylinder. Each such face becomes
//! that analytic surface with the face's range on it, checked point by point over the part of
//! the record it was found on (a revolution's domain, an extruded circle's trims); where the
//! analytic surface's natural normal is the other way round, the face is turned over (its loops
//! reversed, its uses in the shells flipped), which leaves the solid as it was.
//!
//! A revolution of any other profile, or one placed by a matrix that is not a rigid motion,
//! stays a revolution, which the import sends as its exact rational B-spline; any other spline
//! stays a spline.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::borrow::Cow;
use std::f64::consts::{FRAC_PI_2, TAU};

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::Vec3;
use solidcore_record::brep as b;

use super::{R, Unsupported};

/// Halvings one span's extent may take.
const MAX_EXTENT_PIECES: usize = 4096;

/// Knot spans an extruded circle's arc may be read over, and the samples taken in each.
const MAX_SPANS: usize = 1 << 16;
const SAMPLES_PER_SPAN: u32 = 8;

const NOT_ANALYTIC: Unsupported = Unsupported::NotYet("revolved surfaces other than planes, cylinders, cones, spheres and tori");

/// `brep` with every revolution and extruded circle replaced by its analytic surface (borrowed
/// when it has none).
pub(super) fn analytic(brep: &b::Brep) -> R<Cow<'_, b::Brep>> {
    let size = extent(brep);
    let tol = brep.tolerance.max(1e-9 * size);
    let mut out: Option<b::Brep> = None;
    let mut turned = Vec::new();
    for (i, f) in brep.faces.iter().enumerate() {
        // The analytic surface, its range, and the box of the record's parameters it was found
        // over, which `agree` checks it on.
        let found = match &f.surface {
            // One that is none of the analytic kinds goes as its exact rational B-spline
            // (`super::revolution`).
            b::Surface::PlacedRevolution { profile, origin, axis, matrix, forward } => {
                match Revolution::new(profile, *origin, *axis, matrix, *forward).and_then(|r| r.analytic(f.domain)) {
                    Ok((surface, range)) => Some((surface, range, f.domain)),
                    Err(Unsupported::NotYet(_)) => None,
                    Err(e) => return Err(e),
                }
            }
            b::Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
                // A face with a vertex loop has no trim box (`trimmed` gives none) and stays the
                // spline it is, as any spline that is not a cylinder does.
                let found = trimmed(brep, f)?.and_then(|trims| {
                    extruded_circle(u_knots, v_knots, homogeneous, trims, 1e-9 * size.max(1.0)).map(|(surface, range)| (surface, range, trims))
                });
                // A face's trims run at most one turn round a cylinder (SMLib refuses more): one
                // that winds further (a thread's flank) stays the spline it is, which holds any
                // number of turns.
                found.filter(|(_, range, _)| range[0][1] - range[0][0] <= TAU * (1.0 + 1e-9))
            }
            _ => None,
        };
        let Some((mut surface, mut range, checked)) = found else { continue };
        // The angle about the axis starts at 0: the frame turns to the face's first angle (SMLib
        // refuses an analytic range past 360°). A torus's tube angle can't turn so: it is moved by
        // whole turns to lie within one turn either way ([`first_turn`]).
        if !matches!(surface, b::Surface::Plane { .. }) {
            turn_frame(&mut surface, range[0][0]);
            range[0] = [0.0, range[0][1] - range[0][0]];
        }
        if matches!(surface, b::Surface::Torus { .. }) {
            range[1] = first_turn(range[1]);
        }
        // An extruded circle is checked over its trims' box, where it was found and the range
        // it takes, not over the whole domain: the spline may run on past the face off the
        // circle (an arc extended by a straight run-off, then split along the old edge), and
        // that part is no part of the face. SMLib gets the cylinder over the range alone.
        let flip = agree(i, (&f.surface, checked), (&surface, range), tol)?;
        let face = out.get_or_insert_with(|| brep.clone()).faces.get_mut(i).ok_or_else(|| Unsupported::invalid("face"))?;
        face.surface = surface;
        // A face with a NURBS form keeps its domain: it is the form's (its trims are on the form),
        // not the analytic surface's range.
        if f.nurbs.is_none() {
            face.domain = range;
        }
        if flip {
            turned.push(i);
        }
    }
    let Some(mut out) = out else { return Ok(Cow::Borrowed(brep)) };
    for i in turned {
        turn_over(&mut out, i)?;
    }
    Ok(Cow::Owned(out))
}

/// A rational spline that is a circular arc swept straight along the arc's axis, as a cylinder
/// with the face's range on it: one direction linear (two rows of control points), the second
/// row the first moved by one vector at right angles to the circle the first row runs on, the
/// weights alike; a rational quadratic row with a circle's own control points and weights on
/// every span ([`circular_spans`]). `None` where it is not. The range is the face's own, its trims' box `trims`
/// ([`trimmed`]), not the spline's: SMLib's spline of a cylinder's wall may run on past the face,
/// more than a turn round (a blend's support surface extended past the face's ends).
fn extruded_circle(u_knots: &[f64], v_knots: &[f64], net: &[Vec<[f64; 4]>], trims: [[f64; 2]; 2], tol: f64) -> Option<(b::Surface, [[f64; 2]; 2])> {
    let linear = |k: &[f64]| k.len() == 4 && k[0] == k[1] && k[2] == k[3] && k[1] < k[2];
    let (rows, arc_knots, arc_range, line_knots, line_range): ([Vec<[f64; 4]>; 2], &[f64], [f64; 2], &[f64], [f64; 2]) =
        if net.iter().all(|r| r.len() == 2) && linear(v_knots) && !linear(u_knots) {
            ([net.iter().map(|r| r[0]).collect(), net.iter().map(|r| r[1]).collect()], u_knots, trims[0], v_knots, trims[1])
        } else if net.len() == 2 && linear(u_knots) && !linear(v_knots) {
            ([net.first()?.clone(), net.get(1)?.clone()], v_knots, trims[1], u_knots, trims[0])
        } else {
            return None;
        };
    let cart = |h: &[f64; 4]| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    let (first, second) = (&rows[0], &rows[1]);
    let d = cart(second.first()?) - cart(first.first()?);
    let alike = first.iter().zip(second).all(|(p, q)| (p[3] - q[3]).abs() <= 1e-12 * p[3].abs() && (cart(q) - cart(p) - d).len() <= tol);
    if !alike || first.len() != second.len() || !(d.len() > tol) {
        return None;
    }
    // A rational quadratic arc is a circle's only with a circle's own numbers. The fit below
    // cannot say so of a flat one: its points lie within any share of a radius of the circle
    // through three of them once that circle is large enough.
    let quadratic = arc_knots.len() == first.len() + 3;
    if quadratic && !circular_spans(arc_knots, first, tol) {
        return None;
    }
    let arc = ExactCurve::read(&b::Curve::RationalSpline { knots: arc_knots.to_vec(), homogeneous: first.clone() }).ok()?;
    // The circle from the arc's widest span, not from the face's range: three points on a
    // face a small part of a turn round (6 mm of a 3000 mm radius) put the centre off the
    // circle's plane and the radius off by 1e-8 mm, which SMLib does not take back as a cylinder.
    let single = widest_span(arc_knots, first.len())?;
    let fit = circle(&arc, single, arc_range);
    let z = d.normalized()?;
    let aligned = |(_, _, normal): &(Vec3, f64, Vec3)| normal.cross(z).len() <= 1e-9;
    let (center, radius, _) = solidcore_ops::curve_fit::refine_circle(arc_knots, first, single, arc_range, fit.map(|(c, r, n)| (arr(c), r, arr(n))))
        .map(|(c, r, n)| (Vec3::new(c[0], c[1], c[2]), r, Vec3::new(n[0], n[1], n[2])))
        .filter(aligned)
        .or_else(|| fit.filter(aligned))?;
    // Square to the axis (`frame_axes`: `b` along the start's part square to `z`, `a = b × z`):
    // a small arc far out reads its start an ulp off the circle's plane, a lean that a long
    // cylinder carries past its radius (#30027).
    let [a, b] = cad_geom::affine::frame_axes(arr(z), arr(arc.point(arc_range[0])? - center))?;
    let (x, y) = (v3(b), v3([-a[0], -a[1], -a[2]]));
    let on_circle = |q: Vec3| solidcore_ops::curve_fit::point_on_circle(arr(q), [arr(x), arr(y), arr(z)], radius, tol);
    if !quadratic && !on_circle(arc.point(arc_range[0])? - center) {
        return None;
    }
    // The arc's angles from x, unwrapped along its range one knot span at a time: a span of a
    // rational circle is under half a turn, so a few samples in each advance by a small part of
    // a turn however many turns the whole range winds (a count of samples over the whole range
    // advances a turn or more between two where it winds far, and reads them as the same angle).
    // A step of a quarter turn or more is no span of a circle: not an extruded circle.
    let (low, high) = (arc_range[0].min(arc_range[1]), arc_range[0].max(arc_range[1]));
    let mut cuts: Vec<f64> = arc_knots.iter().copied().filter(|k| *k > low && *k < high).collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    if cuts.len() > MAX_SPANS {
        return None;
    }
    let mut stations = vec![low];
    stations.extend(cuts);
    stations.push(high);
    if arc_range[0] > arc_range[1] {
        stations.reverse();
    }
    let mut angle = 0.0;
    let mut prev = 0.0;
    for span in stations.windows(2) {
        let (from, to) = (*span.first()?, *span.get(1)?);
        for i in 1..=SAMPLES_PER_SPAN {
            let q = arc.point(from + (to - from) * f64::from(i) / f64::from(SAMPLES_PER_SPAN))? - center;
            // Higher degrees have no control-point proof of circularity. Advancing
            // angles alone also accepts non-circular rational cubic rows.
            if !quadratic && !on_circle(q) {
                return None;
            }
            let mut a = q.dot(y).det_atan2(q.dot(x));
            while a - prev > std::f64::consts::PI {
                a -= TAU;
            }
            while a - prev < -std::f64::consts::PI {
                a += TAU;
            }
            if (a - prev).abs() >= FRAC_PI_2 {
                return None;
            }
            prev = a;
            angle = a;
        }
    }
    let height = |s: f64| (s - line_knots[1]) / (line_knots[2] - line_knots[1]) * d.len();
    let sorted = |a: f64, b: f64| if a <= b { [a, b] } else { [b, a] };
    let frame = b::Frame { origin: arr(center), x_axis: arr(x), y_axis: arr(y) };
    Some((b::Surface::Cylinder { frame, radius }, [sorted(0.0, angle), sorted(height(line_range[0]), height(line_range[1]))]))
}

/// Whether every Bézier span of a rational quadratic arc (`knots`, homogeneous `row`) is a
/// circular arc by its own numbers, within `tol`: its control triangle has equal legs, and its
/// middle weight over the geometric mean of its end weights is the cosine of the triangle's base
/// angle, so that this ratio times a leg is half the chord (The NURBS Book, §7.3; the ratio is
/// the same however the span is cut out of its arc and however its weights are scaled). Any
/// other weights on the same triangle give another conic through the same ends with the same
/// end tangents.
///
/// The arc's points alone do not say which: a strip of an ellipse 12.5 by 0.0037 mm, 4.6 mm of
/// it near the end of its short axis, has legs of 2.39 and 2.23 mm and a ratio of 0.982 where a
/// circular arc turning as little has 1 − 1.7e-9, yet lies within 4.2e-6 mm of the circle of
/// radius 41 m through three of its points (an allowance of 10⁻⁹ of that radius is 4.1e-5 mm).
fn circular_spans(knots: &[f64], row: &[[f64; 4]], tol: f64) -> bool {
    use solidcraft_geom::bspline::{HPoint, segment};
    let ctrl: Vec<HPoint> = row.iter().map(|h| HPoint { x: h[0], y: h[1], z: h[2], w: h[3] }).collect();
    let (Some(&lo), Some(&hi)) = (knots.get(2), knots.get(row.len())) else { return false };
    let mut ends: Vec<f64> = vec![lo];
    ends.extend(knots.iter().copied().filter(|k| *k > lo && *k < hi));
    ends.push(hi);
    ends.dedup();
    ends.windows(2).all(|w| {
        let &[a, z] = w else { return false };
        let Ok((_, span)) = segment(2, knots, &ctrl, a, z) else { return false };
        let &[p0, p1, p2] = span.as_slice() else { return false };
        if !(p0.w * p2.w > 0.0) {
            return false;
        }
        let cart = |h: HPoint| Vec3::new(h.x / h.w, h.y / h.w, h.z / h.w);
        let (start, apex, end) = (cart(p0), cart(p1), cart(p2));
        let (leg, other, chord) = ((apex - start).len(), (end - apex).len(), (end - start).len());
        let ratio = (p1.w / (p0.w * p2.w).sqrt()).abs();
        (leg - other).abs() <= tol && (ratio * leg - 0.5 * chord).abs() <= tol
    })
}

/// The box in its surface's parameters round face `f`'s loops: each use's pcurve over its edge's
/// interval, its least and greatest u and v ([`pcurve_box`]). The range the face takes of its
/// surface, which may run on past it.
///
/// `None` for a face with a vertex loop (a pole or a collapsed boundary): a vertex has no pcurve
/// to bound, and an SMLib cylinder takes no vertex loop, so such a face is no cylinder's and
/// stays the spline it is. SMLib's fillet leaves one where a blend closes to a point on a
/// spline face (#30299); refusing it refused every fillet whose result had one.
fn trimmed(brep: &b::Brep, f: &b::Face) -> R<Option<[[f64; 2]; 2]>> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for l in &f.loops {
        let b::Loop::Edges { edges } = l else { return Ok(None) };
        for u in edges {
            let interval = brep.edges.get(u.edge as usize).ok_or_else(|| Unsupported::invalid("edge"))?.interval;
            let [ru, rv] = pcurve_box(&u.pcurve, interval).ok_or_else(|| Unsupported::invalid("a pcurve that does not evaluate"))?;
            for (k, r) in [ru, rv].into_iter().enumerate() {
                lo[k] = lo[k].min(r[0]);
                hi[k] = hi[k].max(r[1]);
            }
        }
    }
    if !(lo.iter().chain(&hi).all(|x| x.is_finite()) && lo[0] <= hi[0] && lo[1] <= hi[1]) {
        return Err(Unsupported::invalid("a face without trims"));
    }
    Ok(Some([[lo[0], hi[0]], [lo[1], hi[1]]]))
}

/// A pcurve's least and greatest u and v over `interval`, to rounding: on each Bézier span, the
/// greatest value found at a span's points (its ends, then the ends of its halves) bounds the
/// greatest from below, and its control points' (weights positive) from above; halves whose
/// control points can't beat the best found are dropped, the others halved, until the two meet.
fn pcurve_box(c: &b::Curve2, interval: [f64; 2]) -> Option<[[f64; 2]; 2]> {
    use solidcraft_geom::bspline::{HPoint, bezier_segment, segment};
    let (knots, ctrl): (&[f64], Vec<HPoint>) = match c {
        b::Curve2::Spline { knots, points } => (knots, points.iter().map(|p| HPoint { x: p[0], y: p[1], z: 0.0, w: 1.0 }).collect()),
        b::Curve2::RationalSpline { knots, homogeneous } => {
            (knots, homogeneous.iter().map(|h| HPoint { x: h[0], y: h[1], z: 0.0, w: h[2] }).collect())
        }
    };
    let p = knots.len().checked_sub(ctrl.len() + 1)?;
    let [t0, t1] = interval;
    let mut ends: Vec<f64> = vec![t0];
    ends.extend(knots.iter().copied().filter(|k| *k > t0 && *k < t1));
    ends.push(t1);
    ends.dedup();
    let mut out = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    for w in ends.windows(2) {
        let &[a, z] = w else { continue };
        let (_, span) = segment(p, knots, &ctrl, a, z).ok()?;
        if span.len() != p + 1 {
            return None;
        }
        for (k, r) in out.iter_mut().enumerate() {
            let along = |h: &HPoint| if k == 0 { h.x / h.w } else { h.y / h.w };
            for sign in [1.0, -1.0] {
                let value = |piece: &[HPoint]| -> Option<[f64; 2]> {
                    let (first, last) = (piece.first()?, piece.last()?);
                    let at = (sign * along(first)).max(sign * along(last));
                    let hull = piece.iter().map(|h| sign * along(h)).fold(f64::NEG_INFINITY, f64::max);
                    Some([at, hull])
                };
                let [mut best, _] = value(&span)?;
                let mut pieces = vec![span.clone()];
                let mut work = 0usize;
                while let Some(piece) = pieces.pop() {
                    let [at, hull] = value(&piece)?;
                    best = best.max(at);
                    if hull <= best + 64.0 * f64::EPSILON * (1.0 + best.abs()) {
                        continue;
                    }
                    // Out of work (a pcurve running along its extreme to rounding), the piece's
                    // control points bound it: the box still holds the curve.
                    work += 1;
                    if work > MAX_EXTENT_PIECES {
                        best = hull;
                        continue;
                    }
                    pieces.push(bezier_segment(&piece, 0.0, 0.5).ok()?);
                    pieces.push(bezier_segment(&piece, 0.5, 1.0).ok()?);
                }
                if !best.is_finite() {
                    return None;
                }
                if sign > 0.0 {
                    r[1] = r[1].max(best);
                } else {
                    r[0] = r[0].min(-best);
                }
            }
        }
    }
    Some(out)
}

/// An analytic surface's frame turned by `angle` about its axis: u then counts from there.
fn turn_frame(s: &mut b::Surface, angle: f64) {
    if let b::Surface::Cylinder { frame, .. } | b::Surface::Cone { frame, .. } | b::Surface::Sphere { frame, .. } | b::Surface::Torus { frame, .. } =
        s
    {
        let (x, y) = (v3(frame.x_axis), v3(frame.y_axis));
        let (sin, cos) = angle.det_sin_cos();
        frame.x_axis = arr(x * cos + y * sin);
        frame.y_axis = arr(y * cos - x * sin);
    }
}

/// An angle range moved by whole turns to start in [0, 2π), or a turn lower where it would then
/// end past one turn: SMLib takes angles within [-360°, 360°], each snapped to ±360° within 1e-9°
/// (`snap_angular_boundary_deg`), so a range of at most one turn always fits. A tube from the
/// outer equator up starts a rounding error below 0 and one across it starts below 0: moved to
/// start in [0, 2π), both ended past 360° (tangency-labs/solidcore#3507).
fn first_turn([a, z]: [f64; 2]) -> [f64; 2] {
    let mut shift = (a / TAU).floor() * TAU;
    if (z - shift).to_degrees() > 360.0 + 1e-9 {
        shift += TAU;
    }
    [a - shift, z - shift]
}

/// The body's size from its vertices (1 where it has none).
fn extent(brep: &b::Brep) -> f64 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for v in &brep.vertices {
        for k in 0..3 {
            lo[k] = lo[k].min(v.point[k]);
            hi[k] = hi[k].max(v.point[k]);
        }
    }
    let d = (0..3).map(|k| (hi[k] - lo[k]).det_powi(2)).sum::<f64>().sqrt();
    if d.is_finite() && d > 0.0 { d } else { 1.0 }
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}
fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A revolution in world space: its profile placed, its axis placed, the turning sense.
struct Revolution {
    profile: ExactCurve,
    line: Option<[Vec3; 2]>,
    /// A point on the axis and the axis, oriented so that the revolution's angle turns about it
    /// by the right-hand rule.
    o: Vec3,
    z: Vec3,
    /// The record's (u, v) is (profile, angle).
    forward: bool,
}

impl Revolution {
    fn new(profile: &b::Curve, origin: [f64; 3], axis: [f64; 3], m: &[[f64; 4]; 4], forward: bool) -> R<Revolution> {
        // Column-major: m[column][row]. A rigid motion only (a mirror reverses the turning).
        let col = |c: usize| Vec3::new(m[c][0], m[c][1], m[c][2]);
        let (c0, c1, c2, t) = (col(0), col(1), col(2), col(3));
        let unit = |v: Vec3| (v.len() - 1.0).abs() <= 1e-9;
        if !(m[0][3] == 0.0 && m[1][3] == 0.0 && m[2][3] == 0.0 && m[3][3] == 1.0)
            || !(unit(c0) && unit(c1) && unit(c2))
            || c0.dot(c1).abs() > 1e-9
            || c0.dot(c2).abs() > 1e-9
            || c1.dot(c2).abs() > 1e-9
        {
            return Err(Unsupported::NotYet("revolved surfaces placed by a matrix that is no rigid motion"));
        }
        let det = c0.dot(c1.cross(c2));
        let place = |p: Vec3| c0 * p.x + c1 * p.y + c2 * p.z + t;
        let turn = |d: Vec3| c0 * d.x + c1 * d.y + c2 * d.z;
        let z = turn(v3(axis)).normalized().ok_or_else(|| Unsupported::invalid("revolution axis"))? * det.signum();
        let placed_curve = |c: &b::Curve| -> R<b::Curve> {
            let p = |q: [f64; 3]| arr(place(v3(q)));
            Ok(match c {
                b::Curve::Line { start, end } => b::Curve::Line { start: p(*start), end: p(*end) },
                b::Curve::Circle { frame, radius } => b::Curve::Circle {
                    frame: b::Frame { origin: p(frame.origin), x_axis: arr(turn(v3(frame.x_axis))), y_axis: arr(turn(v3(frame.y_axis))) },
                    radius: *radius,
                },
                b::Curve::Spline { knots, points } => b::Curve::Spline { knots: knots.clone(), points: points.iter().map(|q| p(*q)).collect() },
                b::Curve::RationalSpline { knots, homogeneous } => b::Curve::RationalSpline {
                    knots: knots.clone(),
                    homogeneous: homogeneous
                        .iter()
                        .map(|h| {
                            let w = h[3];
                            let q = place(Vec3::new(h[0], h[1], h[2]) * (1.0 / w));
                            [q.x * w, q.y * w, q.z * w, w]
                        })
                        .collect(),
                },
                _ => return Err(NOT_ANALYTIC),
            })
        };
        let world = placed_curve(profile)?;
        let line = match &world {
            b::Curve::Line { start, end } => Some([v3(*start), v3(*end)]),
            _ => None,
        };
        let profile = ExactCurve::read(&world).map_err(|_| Unsupported::invalid("revolution profile"))?;
        Ok(Revolution { profile, line, o: place(v3(origin)), z, forward })
    }

    /// The profile's parameter range and the angle range of a face's domain.
    fn ranges(&self, domain: [[f64; 2]; 2]) -> ([f64; 2], [f64; 2]) {
        if self.forward { (domain[0], domain[1]) } else { (domain[1], domain[0]) }
    }

    /// `p` relative to the axis: its foot on the axis, its height along z and its radial part.
    fn split(&self, p: Vec3) -> (Vec3, f64, Vec3) {
        let h = (p - self.o).dot(self.z);
        let foot = self.o + self.z * h;
        (foot, h, p - foot)
    }

    /// The analytic surface and the face's range on it: u the angle about z from the profile's
    /// half-plane, v as the surface's kind has it.
    fn analytic(&self, domain: [[f64; 2]; 2]) -> R<(b::Surface, [[f64; 2]; 2])> {
        let (t, angle) = self.ranges(domain);
        let at = |s: f64| self.profile.point(s).ok_or_else(|| Unsupported::invalid("revolution profile"));
        let samples: Vec<Vec3> = (0..=16).map(|i| at(t[0] + (t[1] - t[0]) * f64::from(i) / 16.0)).collect::<R<_>>()?;
        // The profile's half-plane: the radial direction of its point farthest from the axis.
        let far = samples.iter().map(|p| self.split(*p).2).fold(Vec3::ZERO, |best, r| if r.len() > best.len() { r } else { best });
        let x = far.normalized().ok_or(NOT_ANALYTIC)?;
        let y = self.z.cross(x);
        let frame = |o: Vec3| b::Frame { origin: arr(o), x_axis: arr(x), y_axis: arr(y) };
        let sorted = |a: f64, b: f64| if a <= b { [a, b] } else { [b, a] };
        if let Some([s, e]) = self.line {
            let d = e - s;
            let len = d.len();
            if !(len > 0.0) {
                return Err(NOT_ANALYTIC);
            }
            // In a plane through the axis: no component out of the (z, x) plane.
            if (s - self.o).dot(y).abs() > 1e-9 * len.max(1.0) || d.dot(y).abs() > 1e-9 * len {
                return Err(NOT_ANALYTIC);
            }
            let (foot, _, _) = self.split(s);
            let height = |p: Vec3| (p - foot).dot(self.z);
            let radial = |p: Vec3| (p - foot).dot(x);
            let (h0, h1) = (height(at(t[0])?), height(at(t[1])?));
            let (dh, dr) = (d.dot(self.z), d.dot(x));
            if dh.abs() <= 1e-12 * len {
                // A disc or an annulus: the plane square to the axis, its range the box round the
                // sector the line sweeps (each end's radius at both end angles and every quarter
                // turn between: in the plane a point is linear in the radius).
                let (ra, rb) = (radial(at(t[0])?), radial(at(t[1])?));
                let mut angles = vec![angle[0], angle[1]];
                let mut q = (angle[0] / FRAC_PI_2).ceil() * FRAC_PI_2;
                while q < angle[1] && angles.len() < 16 {
                    angles.push(q);
                    q += FRAC_PI_2;
                }
                let corners: Vec<[f64; 2]> = angles.iter().flat_map(|a| [ra, rb].map(|r| [r * a.det_cos(), r * a.det_sin()])).collect();
                let lo = |k: usize| corners.iter().map(|c| c[k]).fold(f64::INFINITY, f64::min);
                let hi = |k: usize| corners.iter().map(|c| c[k]).fold(f64::NEG_INFINITY, f64::max);
                let plane = b::Surface::Plane { origin: arr(foot), u_axis: arr(x), v_axis: arr(y) };
                return Ok((plane, [[lo(0), hi(0)], [lo(1), hi(1)]]));
            }
            let r0 = radial(s) - dr / dh * height(s);
            let v = sorted(h0, h1);
            if dr.abs() <= 1e-12 * len {
                if !(r0 > 0.0) {
                    return Err(NOT_ANALYTIC);
                }
                return Ok((b::Surface::Cylinder { frame: frame(foot), radius: r0 }, [angle, v]));
            }
            // A cone on one side of its apex only.
            let r = |h: f64| r0 + h * dr / dh;
            if r(v[0]) < 0.0 || r(v[1]) < 0.0 {
                return Err(NOT_ANALYTIC);
            }
            let cone = b::Surface::Cone { frame: frame(foot), radius_at_origin: r0, half_angle: (dr / dh).det_atan() };
            return Ok((cone, [angle, v]));
        }
        // A circular profile.
        let (center, radius, normal) = circle(&self.profile, t, t).ok_or(NOT_ANALYTIC)?;
        let slack = 1e-9 * radius.max(1.0);
        if normal.dot(self.z).abs() > 1e-9 || normal.dot(x).abs() > 1e-9 || (center - self.o).dot(y).abs() > slack {
            return Err(NOT_ANALYTIC);
        }
        let (foot, _, off) = self.split(center);
        // The meridian angle of each sample about the circle's centre in the (x, z) plane, unwrapped.
        let meridian = |p: Vec3| {
            let q = p - center;
            q.dot(self.z).det_atan2(q.dot(x))
        };
        let mut angles = Vec::with_capacity(samples.len());
        for p in &samples {
            let mut a = meridian(*p);
            if let Some(prev) = angles.last().copied() {
                while a - prev > std::f64::consts::PI {
                    a -= TAU;
                }
                while a - prev < -std::f64::consts::PI {
                    a += TAU;
                }
            }
            angles.push(a);
        }
        let (first, last) = (angles.first().copied().ok_or(NOT_ANALYTIC)?, angles.last().copied().ok_or(NOT_ANALYTIC)?);
        if off.len() <= slack {
            // A sphere: the latitude is the meridian angle, within the half-plane's [-π/2, π/2].
            let v = sorted(first, last);
            if v[0] < -FRAC_PI_2 - 1e-9 || v[1] > FRAC_PI_2 + 1e-9 {
                return Err(NOT_ANALYTIC);
            }
            let v = [v[0].max(-FRAC_PI_2), v[1].min(FRAC_PI_2)];
            return Ok((b::Surface::Sphere { frame: frame(foot), radius }, [angle, v]));
        }
        // A ring torus only (SMLib has no other): a tube that reaches the axis to rounding (a
        // horn torus, major = minor) is none.
        let major = off.dot(x);
        if !(major > radius + slack) {
            return Err(NOT_ANALYTIC);
        }
        let torus = b::Surface::Torus { frame: frame(foot), major_radius: major, minor_radius: radius, tube_start: 0.0 };
        Ok((torus, [angle, sorted(first, last)]))
    }
}

/// The (u, v) of point `p` on an analytic surface, angles unwrapped to within half a turn of
/// `near`.
fn analytic_uv(s: &b::Surface, p: Vec3, near: [f64; 2]) -> Option<[f64; 2]> {
    let unwrap = |mut a: f64, n: f64| {
        while a - n > std::f64::consts::PI {
            a -= TAU;
        }
        while a - n < -std::f64::consts::PI {
            a += TAU;
        }
        a
    };
    if let b::Surface::Plane { origin, u_axis, v_axis } = s {
        let q = p - v3(*origin);
        return Some([q.dot(v3(*u_axis)), q.dot(v3(*v_axis))]);
    }
    let (frame, round, tube) = match s {
        b::Surface::Cylinder { frame, .. } | b::Surface::Cone { frame, .. } | b::Surface::Sphere { frame, .. } => (frame, 0.0, 0.0),
        b::Surface::Torus { frame, major_radius, tube_start, .. } => (frame, *major_radius, *tube_start),
        _ => return None,
    };
    let (x, y) = (v3(frame.x_axis), v3(frame.y_axis));
    let z = x.cross(y);
    let q = p - v3(frame.origin);
    let (qx, qy, qz) = (q.dot(x), q.dot(y), q.dot(z));
    let u = unwrap(qy.det_atan2(qx), near[0]);
    let r = qx.det_hypot(qy);
    Some(match s {
        b::Surface::Sphere { .. } => [u, qz.det_atan2(r)],
        b::Surface::Torus { .. } => [u, unwrap(qz.det_atan2(r - round) - tube, near[1])],
        _ => [u, qz],
    })
}

/// Checks the analytic surface against the record's over `domain` (the face's domain for a
/// revolution, its trims' box for an extruded circle), 5 × 5 points within
/// `tol`, and says whether their natural normals are opposite (the face must be turned over),
/// read at the domain's middle.
fn agree(face: usize, (record, domain): (&b::Surface, [[f64; 2]; 2]), (analytic, range): (&b::Surface, [[f64; 2]; 2]), tol: f64) -> R<bool> {
    let bad = Unsupported::AnalyticMismatch { face };
    let s = ExactSurface::new(record).map_err(|_| bad.clone())?;
    let a = ExactSurface::new(analytic).map_err(|_| bad.clone())?;
    let [[u0, u1], [v0, v1]] = domain;
    let near = [0.5 * (range[0][0] + range[0][1]), 0.5 * (range[1][0] + range[1][1])];
    let normals = |u: f64, w: f64| -> R<f64> {
        let (p, du, dv) = s.derivs(u, w).ok_or(bad.clone())?;
        let uv = analytic_uv(analytic, p, near).ok_or(bad.clone())?;
        let (q, au, av) = a.derivs(uv[0], uv[1]).ok_or(bad.clone())?;
        if !((p - q).len() <= tol) {
            return Err(bad.clone());
        }
        Ok(du.cross(dv).dot(au.cross(av)))
    };
    for i in 0..=4 {
        for j in 0..=4 {
            normals(u0 + (u1 - u0) * f64::from(i) / 4.0, v0 + (v1 - v0) * f64::from(j) / 4.0)?;
        }
    }
    let d = normals(0.5 * (u0 + u1), 0.5 * (v0 + v1))?;
    if !(d.abs() > 0.0) {
        return Err(bad);
    }
    Ok(d < 0.0)
}

/// The widest knot span of a B-spline with `points` control points on `knots`.
fn widest_span(knots: &[f64], points: usize) -> Option<[f64; 2]> {
    let degree = knots.len().checked_sub(points + 1)?;
    knots.get(degree..=points)?.windows(2).map(|w| [w[0], w[1]]).max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
}

/// The circle a curve runs along over `t`, through its points at `fit` (a range of it on that
/// circle a good part of a turn round, where three points fix the circle to rounding): centre,
/// radius and unit normal (its turning sense over `fit`), checked at 65 points over `t` within
/// 10⁻⁹ of the radius (at least 1 mm).
fn circle(c: &ExactCurve, fit: [f64; 2], t: [f64; 2]) -> Option<(Vec3, f64, Vec3)> {
    let on = |s: f64| c.point(fit[0] + (fit[1] - fit[0]) * s);
    let at = |s: f64| c.point(t[0] + (t[1] - t[0]) * s);
    let (p, q, r) = (on(0.0)?, on(1.0 / 3.0)?, on(2.0 / 3.0)?);
    let (u, w) = (q - p, r - p);
    let normal = u.cross(w);
    let nn = normal.dot(normal);
    if !(nn > 0.0) {
        return None;
    }
    let center = p + (normal.cross(u) * w.dot(w) + w.cross(normal) * u.dot(u)) * (0.5 / nn);
    let radius = (p - center).len();
    let k = normal.normalized()?;
    let slack = 1e-9 * radius.max(1.0);
    for i in 0..=64 {
        let s = at(f64::from(i) / 64.0)?;
        if ((s - center).len() - radius).abs() > slack || (s - center).dot(k).abs() > slack {
            return None;
        }
    }
    Some((center, radius, k))
}

/// Face `face` turned over: its loops run the other way, each use of it in a shell flips, and
/// each of its edges' uses names its new place. The solid is unchanged.
fn turn_over(brep: &mut b::Brep, face: usize) -> R<()> {
    use std::collections::HashMap;
    let index = |x: usize| u32::try_from(x).map_err(|_| Unsupported::invalid("index"));
    let fi = index(face)?;
    let f = brep.faces.get_mut(face).ok_or_else(|| Unsupported::invalid("face"))?;
    // (loop, old position) -> (new position, the use's new direction).
    let mut moved: HashMap<(u32, u32), (u32, bool)> = HashMap::new();
    for (li, l) in f.loops.iter_mut().enumerate() {
        if let b::Loop::Edges { edges } = l {
            let n = edges.len();
            edges.reverse();
            for (p, e) in edges.iter_mut().enumerate() {
                e.forward = !e.forward;
                moved.insert((index(li)?, index(n - 1 - p)?), (index(p)?, e.forward));
            }
        }
    }
    for e in &mut brep.edges {
        for u in e.uses.iter_mut().filter(|u| u.face == fi) {
            let &(position, forward) = moved.get(&(u.r#loop, u.position)).ok_or_else(|| Unsupported::invalid("edge use"))?;
            u.position = position;
            u.upper = !forward;
        }
    }
    for s in &mut brep.shells {
        if let b::Shell::Faces { faces, .. } = s {
            for o in faces.iter_mut().filter(|o| o.face == fi) {
                o.forward = !o.forward;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    #[test]
    fn a_revolution_mismatch_names_its_face_and_remains_an_error() {
        let record = b::Surface::PlacedRevolution {
            profile: Box::new(b::Curve::Line { start: [7.0, 0.0, 0.0], end: [7.0, 0.0, 3.0] }),
            origin: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            matrix: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            forward: true,
        };
        let wrong = b::Surface::Cylinder { frame: b::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 8.0 };
        let error = agree(7, (&record, [[0.0, 1.0], [0.0, FRAC_PI_2]]), (&wrong, [[0.0, FRAC_PI_2], [0.0, 3.0]]), 1e-9).unwrap_err();
        assert_eq!(error.to_string(), "face 7: a surface its analytic form does not match");
    }

    /// A short span between the whole-range sampling stations can leave the circle.
    /// The other spans are exact rational arcs, elevated in homogeneous coordinates.
    #[test]
    fn an_extrusion_off_circle_between_agreement_stations_stays_a_spline() {
        let ends = [0.0_f64, 0.1, 0.102, 1.0];
        let mut row = Vec::new();
        let mut knots = vec![0.0; 4];
        for (i, span) in ends.windows(2).enumerate() {
            let (a, b) = (span[0] * FRAC_PI_2, span[1] * FRAC_PI_2);
            let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
            let w = half.det_cos();
            let p = [
                [7.0 * a.det_cos(), 7.0 * a.det_sin(), 0.0, 1.0],
                [7.0 * mid.det_cos(), 7.0 * mid.det_sin(), 0.0, w],
                [7.0 * b.det_cos(), 7.0 * b.det_sin(), 0.0, 1.0],
            ];
            let mut cubic =
                [p[0], std::array::from_fn(|k| (p[0][k] + 2.0 * p[1][k]) / 3.0), std::array::from_fn(|k| (2.0 * p[1][k] + p[2][k]) / 3.0), p[2]];
            if i == 1 {
                // At the span's midpoint the Bernstein inner coefficients sum to
                // 3/4. Add a radial displacement of at least 7.5e-6 mm there.
                for h in &mut cubic[1..3] {
                    h[0] += 1e-5 * mid.det_cos() * h[3];
                    h[1] += 1e-5 * mid.det_sin() * h[3];
                }
            }
            row.extend(cubic.into_iter().skip(usize::from(i != 0)));
            knots.extend(std::iter::repeat_n(span[1], if i == 2 { 4 } else { 3 }));
        }
        let arc = ExactCurve::read(&b::Curve::RationalSpline { knots: knots.clone(), homogeneous: row.clone() }).unwrap();
        // Neither the 65 circle-fit stations nor agree's five u stations enter
        // (0.1, 0.102). The circle fit therefore succeeds despite the bulge.
        let fit = circle(&arc, [0.102, 1.0], [0.0, 1.0]).unwrap();
        assert!((fit.1 - 7.0).abs() < 1e-10);
        let bump = arc.point(0.101).unwrap();
        assert!(bump.len() - 7.0 > 7e-6);
        let net: Vec<_> = row.into_iter().map(|p @ [x, y, z, w]| vec![p, [x, y, z + 3.0 * w, w]]).collect();
        let record = b::Surface::RationalSpline { u_knots: knots.clone(), v_knots: vec![0.0, 0.0, 1.0, 1.0], homogeneous: net.clone() };
        let cylinder = b::Surface::Cylinder { frame: b::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 7.0 };
        assert!(agree(0, (&record, [[0.0, 1.0]; 2]), (&cylinder, [[0.0, FRAC_PI_2], [0.0, 3.0]]), 1e-8).is_ok());
        // Without the new per-span membership checks this returns a cylinder.
        assert!(extruded_circle(&knots, &[0.0, 0.0, 1.0, 1.0], &net, [[0.0, 1.0]; 2], 1e-8).is_none());
    }

    #[test]
    fn a_wider_fit_off_the_extrusion_axis_preserves_the_aligned_fit() {
        let a = 0.0005_f64;
        let tilt = 1.5e-9_f64;
        let h = std::f64::consts::FRAC_1_SQRT_2;
        // The trim lies on a short, tilted circle, split once by a simple knot. Its
        // continuation is a quarter circle in the plane normal to the extrusion.
        let on = |t: f64, w| [100.0 * t.det_sin() * tilt.det_cos(), 100.0 * t.det_cos(), 100.0 * t.det_sin() * tilt.det_sin(), w];
        let mid = |a: [f64; 4], b: [f64; 4]| std::array::from_fn(|i| 0.5 * (a[i] + b[i]));
        let p0 = on(a, 1.0);
        let p1 = on(a / 2.0, (a / 2.0).det_cos());
        let p2 = [0.0, 100.0, 0.0, 1.0];
        let knots = [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.75, 1.75, 1.75];
        let row = [p0, mid(p0, p1), mid(p1, p2), p2, [-100.0 * h, 100.0 * h, 0.0, h], [-100.0, 0.0, 0.0, 1.0]];
        let net: Vec<_> = row.into_iter().map(|p @ [x, y, z, w]| vec![p, [x, y, z + w, w]]).collect();
        let (surface, _) = extruded_circle(&knots, &[0.0, 0.0, 1.0, 1.0], &net, [[0.0, 1.0]; 2], 1e-7).unwrap();
        assert!(matches!(surface, b::Surface::Cylinder { radius, .. } if (radius - 100.0).abs() < 1e-10));
    }

    /// #30027: the crown at scale 1000 shelled 3000 with its top loop rounded 3000.0001 leaves an
    /// inside round of radius 1e-4 along its top edge, 57000 from the origin and 24000 long. Its
    /// face, as the shell leaves it (the arc with the ends of its extension clipped to the face),
    /// is that cylinder, its frame square to the axis, and the cylinder agrees with the face
    /// within the body's tolerance over the face's whole range. A frame whose first axis is the
    /// start's direction from the centre as read leans 9.1e-9 off square (the start an ulp of 8000
    /// off the centre along the axis); 12000 along the axis that moves the cylinder 1.1e-4, and
    /// the sample at the face's edge there lands 9.1e-5 off the face, past the tolerance.
    #[test]
    fn a_small_extruded_arc_far_from_the_origin_is_a_cylinder_square_to_its_axis() {
        let e = -1.000_000_051_448_789_4e-5;
        let f = 1.000_020_000_000_257_3;
        let u_knots = vec![e, e, e, 0.0, 0.0, 1.0, 1.0, f, f, f];
        let v_knots = vec![6.191_343_344_056_227e-17, 6.191_343_344_056_227e-17, 1.0, 1.0];
        let net = vec![
            vec![
                [57_000.333_801_612_98, 8_000.046_863_384_561, 22_000.128_874_307_527, 1.000_005_857_923_069_5],
                [57_000.333_801_612_97, 32_000.187_453_538_227, 22_000.128_874_307_527, 1.000_005_857_923_069_5],
            ],
            vec![
                [57_000.166_849_136_99, 8_000.023_431_457_967, 22_000.064_436_509_398, 1.000_002_928_932_245_4],
                [57_000.166_849_136_986, 32_000.093_725_831_85, 22_000.064_436_509_398, 1.000_002_928_932_245_4],
            ],
            vec![[56_999.999_9, 8_000.000_000_000_002, 22_000.0, 1.0], [56_999.999_899_999_995, 32_000.0, 22_000.0, 1.0]],
            vec![
                [40_305.086_527_633_21, 5_656.854_249_492_383, 15_556.349_186_104_05, std::f64::consts::FRAC_1_SQRT_2],
                [40_305.086_527_633_204, 22_627.416_997_969_525, 15_556.349_186_104_05, std::f64::consts::FRAC_1_SQRT_2],
            ],
            vec![[57_000.0, 8_000.000_000_000_002, 21_999.999_900_000_006, 1.0], [56_999.999_999_999_99, 32_000.0, 21_999.999_900_000_006, 1.0]],
            vec![
                [57_000.333_898_248_48, 8_000.046_862_912_070_5, 22_000.128_773_006_192, 1.000_005_857_864_008_3],
                [57_000.333_898_248_47, 32_000.187_451_648_268, 22_000.128_773_006_192, 1.000_005_857_864_008_3],
            ],
            vec![
                [57_000.667_809_852_89, 8_000.093_727_698_653, 22_000.257_651_167_3, 1.000_011_715_962_331_4],
                [57_000.667_809_852_88, 32_000.374_910_794_606, 22_000.257_651_167_3, 1.000_011_715_962_331_4],
            ],
        ];
        let domain = [[e, f], [6.191_343_344_056_227e-17, 1.0]];
        // the body's tolerance: 1e-9 of its extent
        let tol = 7.632_168_761_236_874e-5;
        let (mut surface, mut range) = extruded_circle(&u_knots, &v_knots, &net, domain, tol).unwrap();
        turn_frame(&mut surface, range[0][0]);
        range[0] = [0.0, range[0][1] - range[0][0]];
        let b::Surface::Cylinder { frame, radius } = &surface else { panic!("{surface:?}") };
        assert!((radius - 1e-4).abs() < 1e-9, "{radius}");
        // the face's quarter turn (its trims run 1e-5 and 2e-5 of the parameter onto the
        // extension's ends, a few 1e-5 of a radian) and its whole length along the axis
        assert!((range[0][1] - FRAC_PI_2).abs() < 1e-4 && range[1][0].abs() < 1e-6 && (range[1][1] - 24_000.0).abs() < 1e-6, "{range:?}");
        let axis = v3(frame.x_axis).cross(v3(frame.y_axis));
        assert!(axis.x.abs() <= 1e-12 && axis.z.abs() <= 1e-12, "{frame:?}");
        let record = b::Surface::RationalSpline { u_knots, v_knots, homogeneous: net };
        assert!(agree(18, (&record, domain), (&surface, range), tol).is_ok(), "{surface:?} {range:?}");
    }
}
