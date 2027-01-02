//! Edges whose curve is at fault, rebuilt where their two faces meet.
//!
//! An imported edge can hold a curve that is not where its faces meet: it lies off one of them, or
//! it stops, turns back on itself or has a cusp on the way (`SmBSplineCurve::Test #11`–`#14`,
//! `SmBrep::Test #0`–`#2`). The surfaces are sound, and where they cross at an angle they say
//! alone where the edge runs: that curve replaces the edge's own, from the same corner to the same
//! corner, and the trims on both faces are made from it. No surface or corner moves and no
//! tolerance grows. An edge the surfaces do not settle (they touch along it, or a corner is off
//! them) is left as it is, with why.
use std::collections::{BTreeMap, BTreeSet};

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::Vec3;
use solidcore_record::brep::{self as b, Brep, Curve2};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::op_values::EdgeRebuild;

use crate::body::Body;
use crate::retrim::{NewUse, cross, distance, dot, middle, most_repaired, place, sub, with_loops};
use crate::tolerance_heal::stopped;
use crate::{CheckFailure, HealFailure, KernelError, Result};

/// Samples in each span of a curve, enough to see a cusp or a stop between its knots.
const SPAN_SAMPLES: usize = 16;
/// The fewest samples in each span: with fewer, a turn back inside a span falls between them.
const LEAST_SPAN_SAMPLES: usize = 4;
/// About the most samples along an edge: a spline of more spans is sampled more coarsely, though
/// never with fewer than [`LEAST_SPAN_SAMPLES`] in a span.
const MAX_SAMPLES: usize = 4096;
/// A curve slower than this share of its mean speed has stopped.
const STOPPED: f64 = 1e-4;
/// The sine of the least angle two surfaces cross at for their crossing to place an edge.
const LEAST_CROSSING: f64 = 0.02;
/// How much of an edge's tolerance the curve rebuilt for it may use up.
const FIT_SHARE: f64 = 0.1;
/// The check's test of an edge's tolerance against the part's.
const TOO_LOOSE: &str = "SmBrep::Test #59";

/// An edge with the curve it should have.
struct Rebuilt {
    edge: usize,
    curve: b::Curve,
    /// A circle's NURBS form, which a record gives its geometry by.
    nurbs: Option<b::Curve>,
    interval: [f64; 2],
    /// The tolerance the new curve is made to.
    tolerance: f64,
    /// The farthest the old curve was from the new one, at the places it was sampled at.
    moved: f64,
    /// The length of the old curve.
    length: f64,
}

/// `body` with its edges at fault rebuilt where their faces meet, moving none by more than `gap`,
/// when SMLib's check of it then fails fewer tests, no kind of test more often, no tolerance is
/// larger and its volume (an open body's area) is the same to what the edges swept as they moved.
/// `None` when no edge is at fault or none could be rebuilt so. With it, each edge at fault left as
/// it was, by where it is, and why; `own` is the check of `body` where it has been run.
///
/// # Errors
/// SMLib's check stopped or broken.
pub(crate) fn rebuild_edges(body: &Body, gap: f64, own: Option<&CheckFailure>) -> Result<(Option<(Body, EdgeRebuild)>, Vec<String>)> {
    let r = body.record();
    // known already where the check has run on this body
    let checked = if own.is_none() { crate::validation::failing_check(body)?.into_failure() } else { None };
    let own = own.or(checked.as_ref());
    // An edge held so loosely that the check refuses the tolerance itself: how loosely an edge
    // is held then says nothing of whether its curve is where it should be.
    let loose = own.is_some_and(|own| own.tests.iter().any(|t| t.name.starts_with(TOO_LOOSE)));
    let held = |edge: &b::Edge| if loose { r.tolerance } else { edge.tolerance.max(r.tolerance) };
    let mut left = Vec::new();
    let mut rebuilt = Vec::new();
    for (e, edge) in r.edges.iter().enumerate() {
        if !at_fault(r, edge, held(edge)) {
            continue;
        }
        if stopped() {
            return Err(KernelError::Heal(HealFailure::Stopped));
        }
        match meeting_curve(r, edge, held(edge), gap) {
            Ok(new) => rebuilt.push(Rebuilt { edge: e, ..new }),
            Err(why) => left.push((e, why)),
        }
    }
    // An edge whose faces take no new trim must not hold up the others.
    if replaced(r, &rebuilt.iter().collect::<Vec<_>>()).is_err() {
        let mut sound = Vec::with_capacity(rebuilt.len());
        for one in rebuilt {
            if stopped() {
                return Err(KernelError::Heal(HealFailure::Stopped));
            }
            match replaced(r, &[&one]) {
                Ok(_) => sound.push(one),
                Err(why) => left.push((one.edge, why)),
            }
        }
        rebuilt = sound;
    }
    // An edge keeps its number while only curves and trims change.
    let repaired = most_repaired(rebuilt.len(), |some| {
        let some: Vec<&Rebuilt> = some.iter().filter_map(|&k| rebuilt.get(k)).collect();
        with_edges(body, &some, own)
    })?;
    left.extend(repaired.left.into_iter().filter_map(|(k, why)| Some((rebuilt.get(k)?.edge, why))));
    left.sort_unstable();
    let left =
        left.into_iter().map(|(e, why)| format!("the edge at {}: {why}", r.edges.get(e).and_then(middle).map_or("an unknown place".into(), place)));
    Ok((repaired.best, left.collect()))
}

/// `body` with the edges `rebuilt` and how many tests its check then fails, when it is better, and
/// otherwise why not.
fn with_edges(body: &Body, rebuilt: &[&Rebuilt], own: Option<&CheckFailure>) -> Result<std::result::Result<((Body, EdgeRebuild), usize), String>> {
    let record = match replaced(body.record(), rebuilt) {
        Ok(record) => record,
        Err(why) => return Ok(Err(why)),
    };
    let farthest = rebuilt.iter().map(|e| e.moved).fold(0.0, f64::max);
    // The area an edge sweeps on its way, on each of its two faces.
    let swept: f64 = rebuilt.iter().map(|e| e.length * e.moved).sum();
    // A volume is worked out from the faces as if each were the base of a cone from the origin.
    let slack = |m: &crate::BodyMeasure| {
        let far = [m.bbox.min, m.bbox.max].map(|p| p.x.abs().max(p.y.abs()).max(p.z.abs())).into_iter().fold(0.0, f64::max) * 3f64.sqrt();
        [(m.area * farthest).min(swept * (far + (m.bbox.max - m.bbox.min).length())), 2.0 * swept]
    };
    let what = "rebuilding edges where their faces meet";
    Ok(crate::tolerance_heal::kept_if_better(body, own, record, what, slack)?.map(|(out, failed, check)| {
        let heal = EdgeRebuild { edges: rebuilt.len(), farthest, failed, check };
        ((out, heal), failed[1])
    }))
}

/// `r` with the curves `rebuilt` on their edges, and their trims made anew on the faces they bound,
/// each proved to run along its edge all the way to within the edge's own tolerance.
fn replaced(r: &Brep, rebuilt: &[&Rebuilt]) -> std::result::Result<Brep, String> {
    let mut out = r.clone();
    let mut fresh = vec![false; r.edges.len()];
    let mut faces: Vec<usize> = Vec::new();
    let mut corners = BTreeSet::new();
    for new in rebuilt {
        let edge = out.edges.get_mut(new.edge).ok_or("no such edge")?;
        edge.curve = new.curve.clone();
        edge.nurbs = new.nurbs.clone().map(Into::into);
        edge.interval = new.interval;
        edge.tolerance = edge.tolerance.min(new.tolerance);
        corners.extend(edge.vertices);
        faces.extend(edge.uses.iter().map(|u| u.face as usize));
        *fresh.get_mut(new.edge).ok_or("no such edge")? = true;
    }
    faces.sort_unstable();
    faces.dedup();
    for f in faces {
        let loops = out.faces.get(f).ok_or("no such face")?.loops.iter();
        let loops = loops.filter_map(|l| match l {
            b::Loop::Edges { edges } => Some(edges.iter().map(|u| match fresh.get(u.edge as usize) {
                Some(true) => NewUse { edge: u.edge, forward: u.forward, pcurve: None },
                _ => NewUse::kept(u),
            })),
            b::Loop::Vertex { .. } => None,
        });
        let loops = loops.map(Iterator::collect).collect();
        let face = with_loops(&out, f, loops)?;
        *out.faces.get_mut(f).ok_or("no such face")? = face;
    }
    // The curve was placed by samples; that it and its trims are one all along is proved.
    for new in rebuilt {
        match solidcore_ops::curve_gap::edge_trims_hold(&out, new.edge) {
            Ok(true) => {}
            Ok(false) => return Err("its new curve is not proved to lie on its faces all along".into()),
            Err(e) => return Err(format!("whether its new curve lies on its faces could not be worked out: {e}")),
        }
    }
    tightened(&mut out, &corners)?;
    Ok(out)
}

/// The tolerance of each of `corners` brought down to what the edges and faces at it need.
fn tightened(r: &mut Brep, corners: &BTreeSet<u32>) -> std::result::Result<(), String> {
    let mut needs: BTreeMap<u32, f64> = BTreeMap::new();
    for edge in &r.edges {
        if !edge.vertices.iter().any(|v| corners.contains(v)) {
            continue;
        }
        let curve = ExactCurve::new(edge.parameters()).map_err(|e| format!("a curve could not be read: {e:?}"))?;
        for (v, t) in edge.vertices.into_iter().zip(edge.interval) {
            let vertex = r.vertices.get(v as usize).ok_or("a corner is missing")?;
            let end: [f64; 3] = curve.point(t).ok_or("a curve has no point there")?.into();
            let mut far = distance(end, vertex.point);
            for u in &edge.uses {
                let face = r.faces.get(u.face as usize).ok_or("a face is missing")?;
                let surface = ExactSurface::new(face.parameters()).map_err(|e| format!("a face could not be read: {e:?}"))?;
                far = far.max(off(std::slice::from_ref(&surface), vertex.point, vertex.tolerance));
            }
            let need = needs.entry(v).or_insert(r.tolerance);
            // a record's tolerance is twice the distance, with a little over for rounding
            *need = need.max(edge.tolerance).max(2.0 * far * (1.0 + 1e-3));
        }
    }
    for v in corners {
        if let (Some(vertex), Some(need)) = (r.vertices.get_mut(*v as usize), needs.get(v)) {
            vertex.tolerance = vertex.tolerance.min(*need);
        }
    }
    Ok(())
}

/// Whether the curve of `edge` or a trim of it stops, turns back or has a cusp, or the curve lies
/// off a face it bounds by more than the tolerance `held` allows.
fn at_fault(r: &Brep, edge: &b::Edge, held: f64) -> bool {
    if edge.uses.is_empty() {
        return false;
    }
    if let b::Curve::Spline { knots, .. } | b::Curve::RationalSpline { knots, .. } = edge.parameters() {
        let Ok(curve) = ExactCurve::new(edge.parameters()) else { return false };
        let points = sampled(knots, edge.interval).into_iter().filter_map(|t| curve.point(t)).map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>();
        if stops_or_turns(&points, &sampled(knots, edge.interval)) {
            return true;
        }
    }
    let Ok(curve) = ExactCurve::new(edge.parameters()) else { return false };
    let probes: Vec<Vec3> = evenly(edge.interval, SPAN_SAMPLES).into_iter().filter_map(|t| curve.point(t)).collect();
    edge.uses.iter().any(|u| {
        let Some(face) = r.faces.get(u.face as usize) else { return false };
        if trim_stops(face, u, edge.interval) {
            return true;
        }
        let Ok(surface) = ExactSurface::new(face.parameters()) else { return false };
        // a record's tolerance is twice the distance SMLib allows
        let allowed = 0.5 * held;
        probes.iter().any(|&p| off(std::slice::from_ref(&surface), p.into(), 2.0 * allowed) > allowed * (1.0 + 1e-6))
    })
}

/// The trim of use `u` on `face` as a curve of the plane z = 0, with its knots.
fn trim<'a>(face: &'a b::Face, u: &b::EdgeUseRef) -> Option<(&'a [f64], ExactCurve)> {
    let Some(b::Loop::Edges { edges }) = face.loops.get(u.r#loop as usize) else { return None };
    let (knots, curve) = match &*edges.get(u.position as usize)?.pcurve {
        Curve2::Spline { knots, points } => {
            (knots, b::Curve::Spline { knots: knots.clone(), points: points.iter().map(|p| [p[0], p[1], 0.0]).collect() })
        }
        Curve2::RationalSpline { knots, homogeneous } => {
            (knots, b::Curve::RationalSpline { knots: knots.clone(), homogeneous: homogeneous.iter().map(|h| [h[0], h[1], 0.0, h[2]]).collect() })
        }
    };
    Some((knots, ExactCurve::new(&curve).ok()?))
}

/// Whether the trim of use `u` on `face` stops, turns back or has a cusp.
fn trim_stops(face: &b::Face, u: &b::EdgeUseRef, interval: [f64; 2]) -> bool {
    let Some((knots, curve)) = trim(face, u) else { return false };
    let ts = sampled(knots, interval);
    let points: Vec<[f64; 3]> = ts.iter().filter_map(|&t| curve.point(t)).map(|p| [p.x, p.y, p.z]).collect();
    stops_or_turns(&points, &ts)
}

/// Whether a curve through `points` at the parameters `ts` stops between two of them, or turns
/// round by more than a right angle from one step to the next.
fn stops_or_turns(points: &[[f64; 3]], ts: &[f64]) -> bool {
    if points.len() != ts.len() || points.len() < 3 {
        return false;
    }
    let steps: Vec<([f64; 3], f64)> =
        points.windows(2).zip(ts.windows(2)).filter_map(|(p, t)| Some((sub(*p.get(1)?, *p.first()?), t.get(1)? - t.first()?))).collect();
    let length: f64 = steps.iter().map(|(d, _)| dot(*d, *d).sqrt()).sum();
    let time: f64 = steps.iter().map(|(_, t)| t).sum();
    if !(length > 0.0 && time > 0.0) {
        return true;
    }
    let slow = |(d, t): &([f64; 3], f64)| dot(*d, *d).sqrt() < STOPPED * t * length / time;
    // Near a stop of a cubic the speed falls as the square of the distance to it: a step beside
    // one covers a tiny share of its fair length, but not none.
    let near_stop = |w: &[([f64; 3], f64)]| w.iter().any(slow);
    near_stop(&steps) || steps.windows(2).any(|w| matches!(w, [a, b] if dot(a.0, b.0) < 0.0)) || {
        let fair = |(d, t): &([f64; 3], f64)| dot(*d, *d).sqrt() * time / (t * length);
        steps.iter().map(fair).fold(f64::INFINITY, f64::min) < 1.0 / (SPAN_SAMPLES * SPAN_SAMPLES) as f64
    }
}

/// `n + 1` parameters evenly over an interval.
fn evenly([t0, t1]: [f64; 2], n: usize) -> Vec<f64> {
    (0..=n).map(|k| if k == n { t1 } else { t0 + (t1 - t0) * k as f64 / n as f64 }).collect()
}

/// Parameters over `interval` with every knot in it and even steps between them.
fn sampled(knots: &[f64], [t0, t1]: [f64; 2]) -> Vec<f64> {
    let mut stops: Vec<f64> = knots.iter().copied().filter(|t| *t > t0 && *t < t1).collect();
    stops.insert(0, t0);
    stops.push(t1);
    stops.dedup();
    let each = (MAX_SAMPLES / stops.len()).clamp(LEAST_SPAN_SAMPLES, SPAN_SAMPLES);
    let mut out = vec![t0];
    for pair in stops.windows(2) {
        if let [a, b] = *pair {
            out.extend(evenly([a, b], each).into_iter().skip(1));
        }
    }
    out
}

/// Two surfaces crossing at an angle.
struct Crossing {
    surfaces: [ExactSurface; 2],
    reach: f64,
}

impl Crossing {
    /// The point of both surfaces nearest `p`, and the direction they cross in there.
    fn at(&self, p: [f64; 3]) -> std::result::Result<([f64; 3], [f64; 3]), String> {
        let mut x = p;
        for _ in 0..50 {
            let mut planes = [([0.0; 3], 0.0); 2];
            for (plane, surface) in planes.iter_mut().zip(&self.surfaces) {
                let at = Vec3::new(x[0], x[1], x[2]);
                let uv = surface.project(at, None, self.reach).ok_or("it is farther from a face than the gap")?;
                let (foot, du, dv) = surface.derivs(uv[0], uv[1]).ok_or("a face has no point there")?;
                let n = cross([du.x, du.y, du.z], [dv.x, dv.y, dv.z]);
                let len = dot(n, n).sqrt();
                if !(len > 0.0) {
                    return Err("a face has no direction there".into());
                }
                let n = n.map(|c| c / len);
                *plane = (n, dot(n, sub([foot.x, foot.y, foot.z], x)));
            }
            let [(n, d), (m, e)] = planes;
            let along = cross(n, m);
            let sine2 = dot(along, along);
            if sine2 < LEAST_CROSSING * LEAST_CROSSING {
                return Err("its faces touch along it instead of crossing".into());
            }
            // the least step onto both tangent planes
            let c = dot(n, m);
            let [s, t] = [(d - c * e) / sine2, (e - c * d) / sine2];
            let step: [f64; 3] = std::array::from_fn(|k| s * n[k] + t * m[k]);
            x = std::array::from_fn(|k| x[k] + step[k]);
            let size = 1.0 + x.iter().fold(0.0, |a: f64, c| a.max(c.abs()));
            if dot(step, step).sqrt() <= 1e-14 * size {
                let len = sine2.sqrt();
                return Ok((x, along.map(|c| c / len)));
            }
        }
        // rounding keeps the last steps from vanishing: near enough is checked by the caller
        self.at_rest(x)
    }

    fn at_rest(&self, x: [f64; 3]) -> std::result::Result<([f64; 3], [f64; 3]), String> {
        if self.off(x) > 1e-9 {
            return Err("where its faces cross could not be worked out".into());
        }
        let mut n = [[0.0; 3]; 2];
        for (n, surface) in n.iter_mut().zip(&self.surfaces) {
            let uv = surface.project(Vec3::new(x[0], x[1], x[2]), None, self.reach).ok_or("a face lost")?;
            let (_, du, dv) = surface.derivs(uv[0], uv[1]).ok_or("a face has no point there")?;
            *n = cross([du.x, du.y, du.z], [dv.x, dv.y, dv.z]);
        }
        let along = cross(n[0], n[1]);
        let len = dot(along, along).sqrt();
        if len > 0.0 { Ok((x, along.map(|c| c / len))) } else { Err("its faces touch along it instead of crossing".into()) }
    }

    /// How far `p` is from the farther surface (infinite past the reach).
    fn off(&self, p: [f64; 3]) -> f64 {
        off(&self.surfaces, p, self.reach)
    }
}

/// How far `p` is from the farthest of `surfaces` (infinite past `reach`).
fn off(surfaces: &[ExactSurface], p: [f64; 3], reach: f64) -> f64 {
    let at = Vec3::new(p[0], p[1], p[2]);
    let far = |s: &ExactSurface| s.project(at, None, reach).and_then(|uv| s.point(uv)).map_or(f64::INFINITY, |q| distance(q.into(), p));
    surfaces.iter().map(far).fold(0.0, f64::max)
}

/// Where the two faces of `edge` meet from its first corner to its second (its place in the
/// record is the caller's to give).
///
/// # Errors
/// Why the faces do not say, or say it is more than `gap` away.
fn meeting_curve(r: &Brep, edge: &b::Edge, held: f64, gap: f64) -> std::result::Result<Rebuilt, String> {
    let mut faces: Vec<u32> = edge.uses.iter().map(|u| u.face).collect();
    faces.sort_unstable();
    faces.dedup();
    let mut surfaces = Vec::with_capacity(faces.len());
    for f in faces {
        let face = r.faces.get(f as usize).ok_or("a face is missing")?;
        surfaces.push(ExactSurface::new(face.parameters()).map_err(|e| format!("a face could not be read: {e:?}"))?);
    }
    let corner = |v: u32| r.vertices.get(v as usize).ok_or("a corner is missing");
    let ends = [corner(edge.vertices[0])?, corner(edge.vertices[1])?];
    let fine = FIT_SHARE * held;
    let reach = 2.0 * gap;
    for v in ends {
        if off(&surfaces, v.point, reach) > 0.5 * v.tolerance.max(r.tolerance) * (1.0 + 1e-6) {
            return Err("a corner of it is off its faces".into());
        }
    }
    let own = own_points(edge)?;
    let [p, q] = ends.map(|v| v.point);

    let length = lengths_of(&own).last().copied().unwrap_or(0.0);

    // Straight, where the line between its corners lies on every face and is where the edge
    // belongs: also right where the faces touch along it, or one face meets itself.
    if distance(p, q) > 0.0 {
        let far = own.iter().map(|&x| from_segment(x, p, q)).fold(0.0, f64::max);
        let on_faces = || {
            let line = |t: f64| std::array::from_fn(|k| p[k] + t * (q[k] - p[k]));
            evenly([0.0, 1.0], 4 * SPAN_SAMPLES).into_iter().all(|t| off(&surfaces, line(t), reach) <= fine)
        };
        let belongs = || far <= 0.5 * held || is_seam(r, edge) || only_line(&surfaces, [p, q], far, reach, fine);
        if far <= gap && on_faces() && belongs() {
            return Ok(Rebuilt {
                edge: 0,
                curve: b::Curve::Line { start: p, end: q },
                nurbs: None,
                interval: [0.0, 1.0],
                tolerance: held,
                moved: far,
                length,
            });
        }
    }
    let surfaces: [ExactSurface; 2] = surfaces.try_into().map_err(|_| "only one face is at it, which does not say where it runs")?;
    let crossing = Crossing { surfaces, reach };
    let (path, moved) = followed(&crossing, &own, [p, q])?;
    if moved > gap {
        return Err(format!("its faces meet {moved:.3} mm from it, past the gap of {gap} mm"));
    }
    if let Some((curve, nurbs)) = as_circle(&crossing, &path, [p, q], fine) {
        return Ok(Rebuilt { edge: 0, curve, nurbs: Some(nurbs), interval: [0.0, 1.0], tolerance: held, moved, length });
    }
    let (curve, interval) = fitted(&crossing, &path, fine)?;
    Ok(Rebuilt { edge: 0, curve, nurbs: None, interval, tolerance: held, moved, length })
}

/// Whether `edge` is where one face closes on itself: the face uses it twice, at places apart on
/// its surface. Both sides of a cut into a face are at one place, and say nothing of where it runs.
fn is_seam(r: &Brep, edge: &b::Edge) -> bool {
    let [one, other] = edge.uses.as_slice() else { return false };
    let Some(face) = r.faces.get(one.face as usize).filter(|_| one.face == other.face) else { return false };
    let mid = 0.5 * (edge.interval[0] + edge.interval[1]);
    let at = |u: &b::EdgeUseRef| trim(face, u).and_then(|(_, curve)| curve.point(mid)).map(<[f64; 3]>::from);
    let (Some(a), Some(z)) = (at(one), at(other)) else { return false };
    let ends = [one, other].into_iter().filter_map(|u| trim(face, u)).flat_map(|(_, curve)| edge.interval.map(|t| curve.point(t)));
    let ends: Vec<[f64; 3]> = ends.flatten().map(Into::into).collect();
    let size = ends.iter().map(|&e| distance(e, a)).fold(0.0, f64::max);
    distance(a, z) > 1e-3 * size
}

/// Whether the line from `p` to `q`, which lies on all of `surfaces`, is the only one near it that
/// does: moved aside along the first by `far`, it is off another. Two faces on one plane share
/// every line of it.
fn only_line(surfaces: &[ExactSurface], [p, q]: [[f64; 3]; 2], far: f64, reach: f64, fine: f64) -> bool {
    let Some((first, others)) = surfaces.split_first() else { return false };
    let run = sub(q, p);
    let aside_is_off = |t: f64, way: f64| {
        let x: [f64; 3] = std::array::from_fn(|k| p[k] + t * run[k]);
        let uv = first.project(Vec3::new(x[0], x[1], x[2]), None, reach)?;
        let (_, du, dv) = first.derivs(uv[0], uv[1])?;
        let side = cross(cross(du.into(), dv.into()), run);
        let len = dot(side, side).sqrt();
        let y = Vec3::new(x[0] + way * far * side[0] / len, x[1] + way * far * side[1] / len, x[2] + way * far * side[2] / len);
        let foot = first.point(first.project(y, None, reach)?)?;
        Some(off(others, foot.into(), reach) > fine)
    };
    let inside = evenly([0.0, 1.0], SPAN_SAMPLES).into_iter().filter(|t| *t > 0.0 && *t < 1.0);
    !others.is_empty() && inside.flat_map(|t| [(t, -1.0), (t, 1.0)]).all(|(t, way)| aside_is_off(t, way) == Some(true))
}

/// Points along the curve `edge` has.
fn own_points(edge: &b::Edge) -> std::result::Result<Vec<[f64; 3]>, String> {
    let curve = ExactCurve::new(edge.parameters()).map_err(|e| format!("its curve could not be read: {e:?}"))?;
    let ts = match edge.parameters() {
        b::Curve::Spline { knots, .. } | b::Curve::RationalSpline { knots, .. } => sampled(knots, edge.interval),
        _ => evenly(edge.interval, 4 * SPAN_SAMPLES),
    };
    ts.into_iter().map(|t| curve.point(t).map(|p| [p.x, p.y, p.z]).ok_or_else(|| "its curve has no point there".to_owned())).collect()
}

/// How far `x` is from the segment from `p` to `q`.
fn from_segment(x: [f64; 3], p: [f64; 3], q: [f64; 3]) -> f64 {
    let d = sub(q, p);
    let t = (dot(sub(x, p), d) / dot(d, d)).clamp(0.0, 1.0);
    distance(x, std::array::from_fn(|k| p[k] + t * d[k]))
}

/// The crossing followed along the points `own` of the old curve, from one end to the other
/// without going back: its points in order, and how far the old curve was from it at most.
fn followed(crossing: &Crossing, own: &[[f64; 3]], ends: [[f64; 3]; 2]) -> std::result::Result<(Vec<[f64; 3]>, f64), String> {
    let mut on = Vec::with_capacity(own.len());
    let mut moved: f64 = 0.0;
    for &p in own {
        let (x, along) = crossing.at(p)?;
        moved = moved.max(distance(p, x));
        on.push((x, along));
    }
    let [first, last] = [crossing.at(ends[0])?.0, crossing.at(ends[1])?.0];
    // which way along the crossing the edge runs: the way most of its length does
    let run: f64 = on.windows(2).map(|w| if let [a, b] = w { dot(sub(b.0, a.0), a.1) } else { 0.0 }).sum();
    let way = if run < 0.0 { -1.0 } else { 1.0 };
    let total: f64 = on.windows(2).map(|w| if let [a, b] = w { distance(a.0, b.0) } else { 0.0 }).sum();
    let least = 1e-4 * total;
    let mut path: Vec<([f64; 3], [f64; 3])> = vec![(first, crossing.at(first)?.1)];
    for &(x, along) in &on {
        let Some(&(at, dir)) = path.last() else { break };
        let step = sub(x, at);
        if way * dot(step, dir) > least && way * dot(step, along) > least {
            path.push((x, along));
        }
    }
    // nothing at or past the end, which on a closed edge is where the path starts
    while path.len() > 1 && path.last().is_some_and(|&(at, dir)| way * dot(sub(last, at), dir) <= least) {
        path.pop();
    }
    let mut path: Vec<[f64; 3]> = path.into_iter().map(|(x, _)| x).collect();
    path.push(last);
    if path.len() < 3 {
        return Err("too little of its curve is left to follow".into());
    }
    Ok((path, moved))
}

/// The point a share `s` of its length along `path`, each segment's start at `lengths`.
fn along_path(path: &[[f64; 3]], lengths: &[f64], s: f64) -> Option<[f64; 3]> {
    let k = lengths.partition_point(|l| *l <= s).clamp(1, path.len().checked_sub(1)?);
    let ([a, b], [la, lb]) = ([path.get(k - 1)?, path.get(k)?], [lengths.get(k - 1)?, lengths.get(k)?]);
    let t = if lb > la { (s - la) / (lb - la) } else { 0.0 };
    Some(std::array::from_fn(|i| a[i] + t * (b[i] - a[i])))
}

/// The length along `path` at each of its points.
fn lengths_of(path: &[[f64; 3]]) -> Vec<f64> {
    let mut out = vec![0.0];
    let mut sum = 0.0;
    for w in path.windows(2) {
        if let [a, b] = w {
            sum += distance(*a, *b);
            out.push(sum);
        }
    }
    out
}

/// `path` as an arc or a whole circle and its NURBS form on 0..1, where it lies on one that lies
/// on both surfaces to `fine`.
fn as_circle(crossing: &Crossing, path: &[[f64; 3]], ends: [[f64; 3]; 2], fine: f64) -> Option<(b::Curve, b::Curve)> {
    let lengths = lengths_of(path);
    let total = *lengths.last()?;
    let on = |share: f64| along_path(path, &lengths, share * total).and_then(|p| crossing.at(p).ok()).map(|(x, _)| x);
    let whole = distance(ends[0], ends[1]) <= fine.max(1e-9);
    let a = *path.first()?;
    let nurbs = if whole {
        solidcore_ops::curve::circle_through([a, on(1.0 / 3.0)?, on(2.0 / 3.0)?])
    } else {
        solidcore_ops::curve::arc_through([a, on(0.5)?, *path.last()?])
    };
    let nurbs = nurbs.ok()?;
    let exact = ExactCurve::new(&nurbs).ok()?;
    let points: Option<Vec<[f64; 3]>> = evenly([0.0, 1.0], 8 * SPAN_SAMPLES).into_iter().map(|t| exact.point(t).map(Into::into)).collect();
    let points = points?;
    // on both surfaces, and as long as the path it stands for
    let length = *lengths_of(&points).last()?;
    if (length - total).abs() > 0.05 * total || points.iter().any(|&p| crossing.off(p) > fine) {
        return None;
    }
    let circle = solidcore_ops::datum::curve_circle(&nurbs).ok()?;
    let origin: [f64; 3] = circle.centre;
    let z = circle.axis;
    let radius = distance(a, origin);
    let x = sub(a, origin).map(|c| c / radius);
    Some((b::Curve::Circle { frame: b::Frame { origin, x_axis: x, y_axis: cross(z, x) }, radius }, nurbs))
}

/// A cubic through points of the crossing evenly along `path`, as many as put it on both surfaces
/// to `fine` all along.
fn fitted(crossing: &Crossing, path: &[[f64; 3]], fine: f64) -> std::result::Result<(b::Curve, [f64; 2]), String> {
    let lengths = lengths_of(path);
    let total = lengths.last().copied().unwrap_or(0.0);
    for n in [8usize, 16, 32, 64, 128, 256, 512] {
        let mut points = Vec::with_capacity(n + 1);
        for s in evenly([0.0, total], n) {
            points.push(crossing.at(along_path(path, &lengths, s).ok_or("its path was lost")?)?.0);
        }
        let ts = lengths_of(&points);
        let Ok(fit) = solidcore_nurbs::spline::CurveN::interpolate(&ts, &points, 3) else { continue };
        let interval = [0.0, ts.last().copied().unwrap_or(0.0)];
        let curve = b::Curve::Spline { knots: fit.knots, points: fit.ctrl };
        let Ok(exact) = ExactCurve::new(&curve) else { continue };
        let near = |t: f64| exact.point(t).is_some_and(|p| crossing.off([p.x, p.y, p.z]) <= fine);
        let between = ts.windows(2).flat_map(|w| if let [a, b] = *w { evenly([a, b], 5) } else { Vec::new() });
        if between.into_iter().all(near) {
            return Ok((curve, interval));
        }
    }
    Err("no smooth curve follows where its faces cross closely enough".into())
}
