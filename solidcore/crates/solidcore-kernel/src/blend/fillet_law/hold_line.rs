//! Not upstream: the radius law of a round whose contact with one face follows a given curve,
//! the hold line.
//!
//! A rolling-ball round along a chain of edges between faces `A` and `B` puts the centre of its
//! ball, at each point `e(s)` of the chain, in the plane square to the chain there, the radius
//! `r(s)` from both faces; the ball touches `A` at the foot of its centre on `A`. A hold line on
//! `A` fixes that foot: at a point `h` of the line, with `n` the unit normal of `A` at `h` turned to
//! the side of `A` that `B` stands on, the ball's centre is `c = h + r n`, and the radius is the
//! root of
//!
//! `f(r) = d_B(h + r n) - r`,
//!
//! `d_B` the distance from `B`'s surface on the side `h` is on (`f(0) = d_B(h) > 0`: the hold line
//! is off `B`). The root is bracketed from `0` by doubling and closed by the Illinois false
//! position. The centre's foot on the chain (its nearest point, where `c - e(s)` is square to the
//! chain) is the position `s` the radius belongs to, as the law of [`FilletLaw::chain_of_radii`]
//! reads it: each edge its share of the chain, its parameter in proportion within it.
//!
//! On two planes at an angle `phi` meeting in a straight edge, a hold line at the distance `w` from
//! the edge gives `r = w tan(phi / 2)`; at a right angle `r = w`.
//!
//! The hold line is sampled at [`HOLD_SAMPLES`] points evenly along its length, each taken to the
//! nearest point of `A`'s surface. The positions must run one way along the chain, and the line must
//! reach both ends of it: within [`HOLD_END_SLACK`] of the chain an end is carried on from the two
//! samples nearest it, and a line running past an end is cut where its position passes it.
//!
//! No recursion.

use super::radii::{chain_path, chain_shares};
use super::FilletLaw;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::nurbs::knots::Side;
use crate::query::api_queries::{curve_closest_point, surface_closest_point};
use crate::surface::surface::Surface;
use crate::topology::edge as topo_edge;
use crate::topology::face as topo_face;
use crate::topology::vertex as topo_vertex;
use crate::topology::{Brep, EdgeId, FaceId};
use crate::{Result, SolidError, Vec3};

const OP: &str = "blend::fillet_law::FilletLaw::hold_line_radii";

/// How many points of the hold line the law is taken through.
pub const HOLD_SAMPLES: usize = 33;

/// How far, as a share of the chain, the hold line may stop short of an end of the chain and
/// still be carried on to it.
pub const HOLD_END_SLACK: f64 = 0.02;

/// The most doublings that bracket a radius, and the most steps that close it.
const MAX_BRACKET: u32 = 64;
const MAX_CLOSE: u32 = 200;

/// Why a hold line gives no law: what is wrong with it, in a few words.
pub type HoldRefusal = &'static str;

/// One face of the round's two, as the law reads it.
struct Side3<'a> {
    surface: &'a Surface,
}

impl Side3<'_> {
    /// The point of the surface nearest `p`, and the surface's unit normal there.
    fn foot(&self, k: &Kernel, p: Vec3) -> Result<(Vec3, Vec3)> {
        let near = surface_closest_point(k, self.surface, p)?;
        let uv =
            near.uvs.first().copied().ok_or_else(|| {
                SolidError::invalid_input(OP, "a closest point without its (u, v)")
            })?;
        let n = self
            .surface
            .evaluate_normal(k, Point2::new(uv.x, uv.y), Side::Left, Side::Left)?;
        let len = n.length();
        if !(len.is_finite() && len > 0.0) {
            return Err(SolidError::invalid_input(OP, "a face's normal vanishes"));
        }
        Ok((near.closest.point, n * (1.0 / len)))
    }
}

impl FilletLaw {
    /// The (position, radius) points of the rolling-ball law along the chain `edges` (of `b`, one
    /// open chain between the same two faces, 0 at its end nearest `start`) whose round touches
    /// the face the hold line `hold` lies on along that line (module docs), in order of position,
    /// the first at 0 and the last at 1.
    ///
    /// `Ok(Err(why))` for a hold line no law follows: edges that are not one open chain between
    /// two faces, a line of fewer than two points or off both faces, one that touches the other
    /// face, one whose ball finds no radius, one that turns back along the chain, or one that
    /// does not reach both ends of it.
    ///
    /// # Errors
    /// Those of the closest points, the normals and the edges' curves.
    pub fn hold_line_radii(
        k: &Kernel,
        b: &Brep,
        edges: &[EdgeId],
        start: Vec3,
        hold: &[Vec3],
    ) -> Result<std::result::Result<Vec<(f64, f64)>, HoldRefusal>> {
        if hold.len() < 2
            || hold
                .iter()
                .chain([&start])
                .any(|p| ![p.x, p.y, p.z].iter().all(|x| x.is_finite()))
        {
            return Ok(Err("a hold line needs two or more finite points"));
        }
        let Some(path) = chain_path(b, edges, start)? else {
            return Ok(Err("the edges are not one open chain"));
        };
        let Some(shares) = chain_shares(k, b, edges, &path)? else {
            return Ok(Err("the edges are not one open chain"));
        };
        let Some([fa, fb]) = two_faces(b, edges)? else {
            return Ok(Err(
                "a hold line needs the edges to run between the same two faces",
            ));
        };
        let (sa, sb) = (face_surface(b, fa)?, face_surface(b, fb)?);
        // the hold line's face: the one nearer its first point
        let p0 = hold.first().copied().unwrap_or(start);
        let da = surface_closest_point(k, sa, p0)?.closest.distance;
        let db = surface_closest_point(k, sb, p0)?.closest.distance;
        let (on, other, other_face) = if da <= db {
            (Side3 { surface: sa }, Side3 { surface: sb }, fb)
        } else {
            (Side3 { surface: sb }, Side3 { surface: sa }, fa)
        };
        // the chain's edges with their part of the law, in the chain's order
        let total: f64 = shares.iter().sum();
        let mut parts = Vec::with_capacity(path.len());
        let mut run = 0.0;
        for (n, (&(i, reversed), &share)) in path.iter().zip(&shares).enumerate() {
            let from = run / total;
            run += share;
            let to = if n + 1 == path.len() {
                1.0
            } else {
                run / total
            };
            let Some(&e) = edges.get(i) else {
                return Ok(Err("the edges are not one open chain"));
            };
            parts.push((e, reversed, from, to));
        }
        let other_points = face_points(b, other_face)?;
        let scale = chain_scale(k, b, edges)?;
        let mut samples: Vec<(f64, f64)> = Vec::with_capacity(HOLD_SAMPLES);
        for p in resample(hold, HOLD_SAMPLES) {
            let (h, n) = on.foot(k, p)?;
            // the side of the hold line's face the other face stands on
            let lean = other_points
                .iter()
                .map(|q| n.dot(*q - h))
                .fold(
                    0.0_f64,
                    |best, d| if d.abs() > best.abs() { d } else { best },
                );
            if lean.abs() <= 1e-9 * scale {
                return Ok(Err(
                    "the other face does not stand off the hold line's face",
                ));
            }
            let n = if lean < 0.0 { n * -1.0 } else { n };
            // the distance from the other face, signed positive on the hold line's side of it
            let (foot0, m0) = other.foot(k, h)?;
            let side = if m0.dot(h - foot0) < 0.0 { -1.0 } else { 1.0 };
            let gap = |x: Vec3| -> Result<f64> {
                let (q, m) = other.foot(k, x)?;
                Ok(side * m.dot(x - q))
            };
            let f = |r: f64| -> Result<f64> { Ok(gap(h + n * r)? - r) };
            let f0 = f(0.0)?;
            if f0.is_nan() || f0 <= 1e-9 * scale {
                return Ok(Err("the hold line touches the other face"));
            }
            let Some(r) = root(&f, f0, scale)? else {
                return Ok(Err("no ball on the hold line touches the other face"));
            };
            let c = h + n * r;
            let Some(s) = position(k, b, &parts, c)? else {
                return Ok(Err("a ball on the hold line finds no point of the chain"));
            };
            samples.push((s, r));
        }
        Ok(ends(samples))
    }
}

/// The two faces every edge of `edges` lies between, or `None`.
fn two_faces(b: &Brep, edges: &[EdgeId]) -> Result<Option<[FaceId; 2]>> {
    let mut pair: Option<[FaceId; 2]> = None;
    for &e in edges {
        let faces = topo_edge::faces(b, e, None)?;
        let [f, g] = faces[..] else {
            return Ok(None);
        };
        match pair {
            None => pair = Some([f, g]),
            Some([p, q]) if (p == f && q == g) || (p == g && q == f) => {}
            Some(_) => return Ok(None),
        }
    }
    Ok(pair.filter(|[f, g]| f != g))
}

/// The surface of face `f`.
fn face_surface(b: &Brep, f: FaceId) -> Result<&Surface> {
    topo_face::surface(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))
}

/// The points of face `f`'s vertices: where the face stands off another.
fn face_points(b: &Brep, f: FaceId) -> Result<Vec<Vec3>> {
    topo_face::p4::vertices(b, f, None, false, None)?
        .into_iter()
        .map(|v| topo_vertex::point(b, v))
        .collect()
}

/// The length of the chain: the scale the law's small quantities are measured against.
fn chain_scale(k: &Kernel, b: &Brep, edges: &[EdgeId]) -> Result<f64> {
    let mut total = 0.0;
    for &e in edges {
        if let Some(curve) = b.edge(e)?.curve.as_ref() {
            let interval = topo_edge::interval(b, e)?;
            total += curve.length(k, &interval, crate::math::EFF_ZERO)?;
        }
    }
    Ok(if total.is_finite() && total > 0.0 {
        total
    } else {
        1.0
    })
}

/// `n` points evenly along the polyline `pts` by length, its ends among them.
fn resample(pts: &[Vec3], n: usize) -> Vec<Vec3> {
    let lengths: Vec<f64> = pts
        .windows(2)
        .map(|w| match w {
            [a, b] => a.distance(*b),
            _ => 0.0,
        })
        .collect();
    let total: f64 = lengths.iter().sum();
    let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else {
        return Vec::new();
    };
    if total.is_nan() || total <= 0.0 || n < 2 {
        return vec![first, last];
    }
    let mut out = Vec::with_capacity(n);
    let (mut seg, mut before) = (0usize, 0.0);
    for j in 0..n {
        let at = total * j as f64 / (n - 1) as f64;
        while seg + 1 < lengths.len() && before + lengths.get(seg).copied().unwrap_or(0.0) < at {
            before += lengths.get(seg).copied().unwrap_or(0.0);
            seg += 1;
        }
        let len = lengths.get(seg).copied().unwrap_or(0.0);
        let (Some(&a), Some(&b)) = (pts.get(seg), pts.get(seg + 1)) else {
            out.push(last);
            continue;
        };
        let t = if len > 0.0 {
            ((at - before) / len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(if j + 1 == n { last } else { a + (b - a) * t });
    }
    out
}

/// The root of `f` above 0, `f(0) = f0 > 0`: bracketed by doubling from the scale's millionth,
/// closed by the Illinois false position to the rounding of the scale. `None` when no sign
/// change is found below a thousand times the scale.
fn root(f: &impl Fn(f64) -> Result<f64>, f0: f64, scale: f64) -> Result<Option<f64>> {
    let (mut lo, mut flo) = (0.0, f0);
    let mut hi = f0.max(1e-6 * scale);
    let mut fhi = f(hi)?;
    let mut n = 0;
    while fhi > 0.0 {
        n += 1;
        if n > MAX_BRACKET || hi > 1e3 * scale {
            return Ok(None);
        }
        (lo, flo) = (hi, fhi);
        hi *= 2.0;
        fhi = f(hi)?;
    }
    if !fhi.is_finite() {
        return Ok(None);
    }
    let tol = 4.0 * f64::EPSILON * scale;
    let mut kept = 0i8;
    for _ in 0..MAX_CLOSE {
        let x = (lo * fhi - hi * flo) / (fhi - flo);
        let x = if x.is_finite() && x > lo && x < hi {
            x
        } else {
            0.5 * (lo + hi)
        };
        let fx = f(x)?;
        if fx.abs() <= tol || hi - lo <= tol {
            return Ok(Some(x));
        }
        if fx > 0.0 {
            (lo, flo) = (x, fx);
            if kept == 1 {
                fhi *= 0.5;
            }
            kept = 1;
        } else {
            (hi, fhi) = (x, fx);
            if kept == -1 {
                flo *= 0.5;
            }
            kept = -1;
        }
    }
    Ok(Some(0.5 * (lo + hi)))
}

/// The position along the chain (its parts: edge, reversed, from, to) of the foot of `c` on it:
/// the edge whose nearest point is nearest, the position in proportion to its parameter.
fn position(
    k: &Kernel,
    b: &Brep,
    parts: &[(EdgeId, bool, f64, f64)],
    c: Vec3,
) -> Result<Option<f64>> {
    let mut best: Option<(f64, f64)> = None;
    for &(e, reversed, from, to) in parts {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            return Ok(None);
        };
        let interval = topo_edge::interval(b, e)?;
        let (lo, hi) = (interval.min(), interval.max());
        if hi.is_nan() || lo.is_nan() || hi <= lo {
            return Ok(None);
        }
        let t = curve_closest_point(k, curve, c)?.parameter.clamp(lo, hi);
        let d = curve.evaluate_point(k, t)?.distance(c);
        let along = (t - lo) / (hi - lo);
        let along = if reversed { 1.0 - along } else { along };
        let s = from + along * (to - from);
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, s));
        }
    }
    Ok(best.map(|(_, s)| s))
}

/// The samples as a law from 0 to 1: in order of position (turned round if they run back), cut
/// where they pass an end and carried on to an end they stop short of (module docs).
fn ends(mut samples: Vec<(f64, f64)>) -> std::result::Result<Vec<(f64, f64)>, HoldRefusal> {
    if matches!((samples.first(), samples.last()), (Some(a), Some(b)) if a.0 > b.0) {
        samples.reverse();
    }
    if samples
        .windows(2)
        .any(|w| matches!(w, [a, b] if b.0 <= a.0))
    {
        return Err("the hold line turns back along the chain");
    }
    // the radius at `s`, straight between (or on from) the samples `a` and `b`
    let along = |a: (f64, f64), b: (f64, f64), s: f64| a.1 + (b.1 - a.1) * (s - a.0) / (b.0 - a.0);
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(samples.len() + 2);
    for (i, &p) in samples.iter().enumerate() {
        let next = samples.get(i + 1).copied();
        if p.0 < 0.0 {
            if let Some(q) = next.filter(|q| q.0 > 0.0) {
                out.push((0.0, along(p, q, 0.0)));
            }
            continue;
        }
        if p.0 > 1.0 {
            if let Some(&a) = out.last().filter(|a| a.0 < 1.0) {
                out.push((1.0, along(a, p, 1.0)));
            }
            break;
        }
        out.push(p);
    }
    match (out.first().copied(), out.get(1).copied()) {
        (Some(a), Some(b)) if a.0 > 0.0 && a.0 <= HOLD_END_SLACK => {
            if let Some(first) = out.first_mut() {
                *first = (0.0, along(a, b, 0.0));
            }
        }
        (Some(a), Some(_)) if a.0 > 0.0 => {
            return Err("the hold line stops short of the start of the chain")
        }
        (Some(_), Some(_)) => {}
        _ => return Err("the hold line does not run along the chain"),
    }
    let n = out.len();
    match (out.get(n.wrapping_sub(2)).copied(), out.last().copied()) {
        (Some(a), Some(b)) if b.0 < 1.0 && b.0 >= 1.0 - HOLD_END_SLACK => {
            if let Some(last) = out.last_mut() {
                *last = (1.0, along(a, b, 1.0));
            }
        }
        (Some(_), Some(b)) if b.0 < 1.0 => {
            return Err("the hold line stops short of the end of the chain")
        }
        _ => {}
    }
    if out.iter().any(|&(_, r)| !(r.is_finite() && r > 0.0)) {
        return Err("the hold line gives a radius that is not positive");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A straight polyline is resampled evenly, its ends kept exactly.
    #[test]
    fn a_hold_line_is_sampled_evenly_by_length() {
        let pts = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 0.0),
        ];
        let s = resample(&pts, 5);
        let xs: Vec<f64> = s.iter().map(|p| p.x).collect();
        assert_eq!(xs, vec![0.0, 1.0, 2.0, 3.0, 4.0]);
    }

    /// The root of `r -> w - r` (a hold line `w` from the edge between two planes square to each
    /// other) is `w`.
    #[test]
    fn the_ball_on_square_planes_has_the_hold_lines_distance() {
        for w in [0.25, 2.0, 7.5, 40.0] {
            let r = root(&|r: f64| Ok(w - r), w, 20.0).unwrap().unwrap();
            assert!((r - w).abs() <= 1e-12 * w.max(1.0), "{w} {r}");
        }
        // planes at 60 degrees: the centre at h + r n is r from the other plane where
        // w sin(60) - r cos(60) = r, r = w tan(30)
        let (w, s3) = (3.0_f64, 3.0_f64.sqrt());
        let r = root(&|r: f64| Ok(w * s3 / 2.0 - r / 2.0 - r), w, 10.0)
            .unwrap()
            .unwrap();
        assert!((r - w / s3).abs() <= 1e-12, "{r}");
        // no sign change: no ball
        assert!(root(&|r: f64| Ok(1.0 + r), 1.0, 1.0).unwrap().is_none());
    }

    /// Samples past the ends are cut at 0 and 1; a short end within the slack is carried on;
    /// one further short, or a line turning back, is refused.
    #[test]
    fn the_law_runs_from_end_to_end() {
        let law = ends(vec![(-0.5, 1.0), (0.5, 2.0), (1.5, 3.0)]).unwrap();
        assert_eq!(law, vec![(0.0, 1.5), (0.5, 2.0), (1.0, 2.5)]);
        let law = ends(vec![(1.0, 3.0), (0.5, 2.0), (0.01, 1.02)]).unwrap();
        assert_eq!(law.first().map(|p| p.0), Some(0.0));
        assert!((law.first().unwrap().1 - 1.0).abs() < 1e-12);
        assert!(ends(vec![(0.1, 1.0), (1.0, 2.0)]).is_err());
        assert!(ends(vec![(0.0, 1.0), (0.9, 2.0)]).is_err());
        assert!(ends(vec![(0.0, 1.0), (0.6, 2.0), (0.4, 2.0), (1.0, 1.0)]).is_err());
    }
}
