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
//! The hold line is read at each of its own points and at [`HOLD_SAMPLES`] more evenly along its
//! length, each taken to the nearest point of `A`'s surface. The positions must run one way along the
//! chain, and the line must reach both ends of it: within [`HOLD_END_SLACK`] of the chain an end is
//! carried on from the two samples nearest it. A line running past an end is cut there: past the end
//! of an edge the position goes on along the edge's tangent, so it passes 0 or 1 and is cut where it
//! does; where `A`'s surface itself ends first, the line is cut at the surface's end and goes on from there
//! straight ahead in the surface's tangent plane, up to the chain's end (the ball touches past the
//! surface there: the chain meets the surface's side at an angle), as does a line that ends on the
//! surface's side. Where no ball touches the line so carried on, the law itself is carried on straight.
//!
//! No recursion.

use super::radii::{chain_path, chain_shares};
use super::FilletLaw;
use crate::curve::curve::Curve;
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

/// How many points evenly along the hold line are read besides its own.
pub const HOLD_SAMPLES: usize = 129;

/// Points of the line nearer than this share of its length are read as one.
const SAME_POINT: f64 = 1e-6;

/// How far off the end of a surface, as a share of the chain, a point of the line is past it.
const OFF_END: f64 = 1e-7;

/// How near a side of a surface's parameter box, as a share of the box, a (u, v) is on it.
const AT_SIDE: f64 = 1e-9;

/// Bisections that find where the line passes an end of the chain.
const PASS_STEPS: usize = 40;

/// How far short of the end of its surface, as a share of the chain, the line may stop and be one
/// the surface ends: a line drawn to the surface's side.
const TO_END: f64 = 1e-5;

/// Bisections that find where the line runs off the end of its surface.
const END_STEPS: usize = 60;

/// One point of a hold line's law: the position along the chain (0 to 1), the ball's radius
/// there, and how far the hold line lies from the chain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoldPoint {
    /// Along the chain, 0 at its start and 1 at its end.
    pub position: f64,
    /// The ball's radius there.
    pub radius: f64,
    /// The hold line's distance from the chain there.
    pub reach: f64,
}

/// How far, as a share of the chain, the hold line may stop short of an end of the chain and
/// still be carried on to it.
pub const HOLD_END_SLACK: f64 = 0.02;

/// How far apart along the chain the two samples lie that say which way the law runs at an end
/// it is carried on to.
const CARRY_SPAN: f64 = 1e-3;

/// How many steps a chain's length makes of a line carried on past its surface, and the most it is
/// carried on by: twice the chain's length.
const CARRY_STEPS: f64 = 64.0;
const MOST_CARRIED: u32 = 128;

/// How much of the line, as a share of the chain, may run on over its surface past an end of the
/// chain that lies on the surface's own side. The round is carried on there with no ball, so it
/// follows the line less closely the longer that is.
const MOST_PAST: f64 = 0.25;

/// How many points of the law lie on a stretch it is carried on over, between its two ends: with
/// none a smooth law leaves the last sample at another slope than the line has there.
const CARRY_POINTS: u32 = 7;

/// The most doublings that bracket a radius, and the most steps that close it.
const MAX_BRACKET: u32 = 64;
const MAX_CLOSE: u32 = 200;

/// Why a hold line gives no law: what is wrong with it, in a few words.
pub type HoldRefusal = &'static str;

/// The part of a hold line over its surface, and whether its first and its last end are where the
/// surface ends ([`on_surface`]).
type OnSurface = (Vec<Vec3>, [bool; 2]);

/// A point of the line the law reads, with the surface's unit normal at its end for one carried on
/// past it ([`carried_on`]).
type OnLine = (Vec3, Option<Vec3>);

/// The ball at a point of the line, or why there is none.
type Sampled = std::result::Result<HoldPoint, HoldRefusal>;

/// One face of the round's two, as the law reads it.
struct Side3<'a> {
    surface: &'a Surface,
}

impl Side3<'_> {
    /// The point of the surface nearest `p`, and its (u, v).
    fn nearest(&self, k: &Kernel, p: Vec3) -> Result<(Vec3, Point2)> {
        let near = surface_closest_point(k, self.surface, p)?;
        let uv =
            near.uvs.first().copied().ok_or_else(|| {
                SolidError::invalid_input(OP, "a closest point without its (u, v)")
            })?;
        Ok((near.closest.point, uv))
    }

    /// The point of the surface nearest `p`, and the surface's unit normal there.
    fn foot(&self, k: &Kernel, p: Vec3) -> Result<(Vec3, Vec3)> {
        let (q, uv) = self.nearest(k, p)?;
        let n = self
            .surface
            .evaluate_normal(k, Point2::new(uv.x, uv.y), Side::Left, Side::Left)?;
        let len = n.length();
        if !(len.is_finite() && len > 0.0) {
            return Err(SolidError::invalid_input(OP, "a face's normal vanishes"));
        }
        Ok((q, n * (1.0 / len)))
    }

    /// Whether `p` lies past an end of the surface, by more than `slack`: its nearest point is
    /// then on a side of the surface's parameter box, and `p` off beyond that side, square to
    /// the normal. A nearest point inside the box, or one on a side with `p` over it, is found
    /// only to the solve's tolerance: how far it slid along the surface is not past an end.
    fn past_end(&self, k: &Kernel, p: Vec3, slack: f64) -> Result<bool> {
        let (q, uv) = self.nearest(k, p)?;
        let box_ = self.surface.natural_uv_domain_with_nurb(k)?;
        let (_, du, dv) = self.surface.evaluate_1st_derivatives(k, uv, true, true)?;
        let w = p - q;
        for (at, lo, hi, along, across) in [
            (uv.x, box_.min.x, box_.max.x, du, dv),
            (uv.y, box_.min.y, box_.max.y, dv, du),
        ] {
            let near = AT_SIDE * (hi - lo);
            let out = if at - lo <= near {
                -1.0
            } else if hi - at <= near {
                1.0
            } else {
                continue;
            };
            // the direction in the surface square to that side, out over it
            let Ok(side) = across.unitize() else {
                continue;
            };
            let Ok(beyond) = (along - side * along.dot(side)).unitize() else {
                continue;
            };
            if w.dot(beyond) * out > slack {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl FilletLaw {
    /// The points of the rolling-ball law along the chain `edges` (of `b`, one open chain between
    /// the same two faces, 0 at its end nearest `start`) whose round touches the face `on` lies on
    /// (the one of the two whose surface is nearer that point) along the hold line `hold` (module
    /// docs), in order of position, the first at 0 and the last at 1.
    ///
    /// `Ok(Err(why))` for a hold line no law follows: edges that are not one open chain between
    /// two faces, a line of fewer than two points or off the face, one that touches the other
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
        on: Vec3,
    ) -> Result<std::result::Result<Vec<HoldPoint>, HoldRefusal>> {
        if hold.len() < 2
            || hold
                .iter()
                .chain([&start, &on])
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
        let da = surface_closest_point(k, &sa, on)?.closest.distance;
        let db = surface_closest_point(k, &sb, on)?.closest.distance;
        let (on, other, other_face) = if da <= db {
            (Side3 { surface: &sa }, Side3 { surface: &sb }, fb)
        } else {
            (Side3 { surface: &sb }, Side3 { surface: &sa }, fa)
        };
        // the chain's edges with their part of the law, in the chain's order
        let total: f64 = shares.iter().sum();
        let mut parts = Vec::new();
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
            let Some(curve) = topo_edge::evaluation_curve(b, e)? else {
                return Ok(Err("an edge of the chain has no curve"));
            };
            let interval = topo_edge::interval(b, e)?;
            let (lo, hi) = (interval.min(), interval.max());
            if hi.is_nan() || lo.is_nan() || hi <= lo {
                return Ok(Err("an edge of the chain has no length"));
            }
            parts.push(Part {
                curve,
                lo,
                hi,
                reversed,
                from,
                to,
            });
        }
        let other_points = face_points(b, other_face)?;
        let scale = chain_scale(k, b, edges)?;
        let (line, cut) = match on_surface(k, &on, &stations(hold, HOLD_SAMPLES), OFF_END * scale)?
        {
            // read as closely over the surface as a line that ends with it
            Ok((line, cut)) => (stations(&line, HOLD_SAMPLES), cut),
            Err(why) => return Ok(Err(why)),
        };
        // the ball at a point of the line: on its surface, or past its end in the tangent plane there
        // (`past`, the unit normal at that end)
        let sample = |p: Vec3, past: Option<Vec3>| -> Result<Sampled> {
            let (h, n) = match past {
                Some(n) => (p, n),
                None => on.foot(k, p)?,
            };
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
            let Some((position, foot)) = position(k, &parts, c, scale)? else {
                return Ok(Err("a ball on the hold line finds no point of the chain"));
            };
            Ok(Ok(HoldPoint {
                position,
                radius: r,
                reach: h.distance(foot),
            }))
        };
        let line = carried_on(k, &on, line, cut, scale / CARRY_STEPS, &sample)?;
        let mut sampled: Vec<(OnLine, Sampled)> = Vec::new();
        for p in line {
            sampled.push((p, sample(p.0, p.1)?));
        }
        for (end, over) in past_the_chain(&sampled) {
            if over > MOST_PAST * scale && seam_ends_with(k, &on, &parts, end, OFF_END * scale)? {
                return Ok(Err("the seam leans back from the hold line at an end, so the round would leave the line well before its surface ends"));
            }
        }
        let line = match balls(sampled) {
            Ok(line) => line,
            Err(why) => return Ok(Err(why)),
        };
        let mut samples: Vec<HoldPoint> = Vec::new();
        let mut before: Option<OnLine> = None;
        for (p, at) in line {
            if let (Some(q), Some(last)) = (before, samples.last().copied()) {
                let mut ends = [0.0, 1.0];
                if last.position > at.position {
                    ends.reverse();
                }
                for end in ends {
                    if (last.position < end) == (at.position < end)
                        || last.position == end
                        || at.position == end
                    {
                        continue;
                    }
                    if let Some(on_end) = passes(&sample, (q, last), p, end)? {
                        samples.push(on_end);
                    }
                }
            }
            samples.push(at);
            before = Some(p);
        }
        Ok(ends(samples, cut))
    }
}

/// Whether a sampled point's ball stands on the chain, neither past an end of it nor without one.
fn on_chain(at: &Sampled) -> bool {
    matches!(at, Ok(at) if (0.0..=1.0).contains(&at.position))
}

/// The balls of the line, less those past an end of the chain that a point with none lies beyond:
/// there the line is cut, whatever becomes of it further on (past a hollow seam's end the tangent
/// it goes on along can cross the line). Refused where a point with no ball lies on the way.
fn balls(
    sampled: Vec<(OnLine, Sampled)>,
) -> std::result::Result<Vec<(OnLine, HoldPoint)>, HoldRefusal> {
    let first = sampled.iter().position(|(_, at)| on_chain(at));
    let last = sampled.iter().rposition(|(_, at)| on_chain(at));
    let mut out: Vec<(OnLine, HoldPoint)> = Vec::new();
    let mut none: Option<HoldRefusal> = None;
    for (i, (p, at)) in sampled.into_iter().enumerate() {
        match at {
            Ok(at) => {
                if let Some(why) = none.filter(|_| out.is_empty() && first == Some(i)) {
                    return Err(why);
                }
                out.push((p, at));
            }
            // before the chain's end the line comes in by: a ball past that end has to follow
            Err(why) if first.is_some_and(|f| i < f) => {
                none = Some(why);
                out.clear();
            }
            // past the end it leaves by, with a ball past that end behind it
            Err(_)
                if last.is_some_and(|l| i > l)
                    && out.last().is_some_and(|(_, q)| !on_chain(&Ok(*q))) =>
            {
                break;
            }
            Err(why) => return Err(why),
        }
    }
    Ok(out)
}

/// How long the line runs over its surface past each end of the chain, with that end (0 or 1): the
/// one it comes in by, then the one it leaves by.
fn past_the_chain(sampled: &[(OnLine, Sampled)]) -> Vec<(f64, f64)> {
    let first = sampled.iter().position(|(_, at)| on_chain(at));
    let last = sampled.iter().rposition(|(_, at)| on_chain(at));
    let (Some(first), Some(last)) = (first, last) else {
        return Vec::new();
    };
    let at = |i: usize| match sampled.get(i) {
        Some((_, Ok(at))) => at.position,
        _ => 0.0,
    };
    let length = |from: usize, to: usize| -> f64 {
        sampled
            .iter()
            .take(to + 1)
            .skip(from)
            .filter(|((_, past), _)| past.is_none())
            .map(|((p, _), _)| *p)
            .collect::<Vec<_>>()
            .windows(2)
            .fold(0.0, |sum, w| match w {
                [a, b] => sum + a.distance(*b),
                _ => sum,
            })
    };
    let (comes, leaves) = if at(first) <= at(last) {
        (0.0, 1.0)
    } else {
        (1.0, 0.0)
    };
    vec![
        (comes, length(0, first)),
        (leaves, length(last, sampled.len())),
    ]
}

/// Whether the chain's end `end` (0 or 1) lies on a side of the surface of `on`: carried on a little
/// along its tangent it is past the surface's end.
fn seam_ends_with(
    k: &Kernel,
    on: &Side3<'_>,
    parts: &[Part],
    end: f64,
    slack: f64,
) -> Result<bool> {
    let Some(part) = (if end > 0.0 {
        parts.last()
    } else {
        parts.first()
    }) else {
        return Ok(false);
    };
    let high = (end > 0.0) != part.reversed;
    let (t, out) = if high {
        (part.hi, 1.0)
    } else {
        (part.lo, -1.0)
    };
    let d = part.curve.evaluate(k, t, 1, false, true)?;
    let (Some(&p), Some(Ok(way))) = (d.first(), d.get(1).map(|v| v.unitize())) else {
        return Ok(false);
    };
    on.past_end(k, p + way * (out * 100.0 * slack), slack)
}

/// The line `pts` over the surface of `on`, carried on past each end that is where the surface ends
/// (`cut`) and lies between the chain's ends: straight ahead in the surface's tangent plane, by
/// `step`s, to the first point past an end of the chain. Not carried on where a ball touches no such
/// point, where it turns back along the chain, where none is past an end within [`MOST_CARRIED`]
/// steps, or where the line ends within [`HOLD_END_SLACK`] of the chain's end already.
fn carried_on(
    k: &Kernel,
    on: &Side3<'_>,
    pts: Vec<Vec3>,
    cut: [bool; 2],
    step: f64,
    sample: &impl Fn(Vec3, Option<Vec3>) -> Result<Sampled>,
) -> Result<Vec<OnLine>> {
    let within = |at: &HoldPoint| at.position > 0.0 && at.position < 1.0;
    let on_from = |last: Option<&Vec3>, before: Option<&Vec3>| -> Result<Vec<OnLine>> {
        let (Some(&last), Some(&before)) = (last, before) else {
            return Ok(Vec::new());
        };
        let (h, n) = on.foot(k, last)?;
        let ahead = last - before;
        let Ok(ahead) = (ahead - n * ahead.dot(n)).unitize() else {
            return Ok(Vec::new());
        };
        let (Ok(from), Ok(at)) = (sample(before, None)?, sample(last, None)?) else {
            return Ok(Vec::new());
        };
        if !within(&at) {
            return Ok(Vec::new());
        }
        let up = at.position > from.position;
        // near enough for the law to be carried on as it runs ([`ends`])
        let short = if up { 1.0 - at.position } else { at.position };
        if short <= HOLD_END_SLACK {
            return Ok(Vec::new());
        }
        let mut reached = at.position;
        let mut out = Vec::new();
        for i in 1..=MOST_CARRIED {
            let p = h + ahead * (step * f64::from(i));
            let Ok(at) = sample(p, Some(n))? else { break };
            if at.position == reached || (at.position > reached) != up {
                break;
            }
            reached = at.position;
            out.push((p, Some(n)));
            if !within(&at) {
                return Ok(out);
            }
        }
        Ok(Vec::new())
    };
    let mut line = Vec::new();
    if cut[0] {
        line = on_from(pts.first(), pts.get(1))?;
        line.reverse();
    }
    let mut after = Vec::new();
    if cut[1] {
        after = on_from(pts.last(), pts.iter().rev().nth(1))?;
    }
    line.extend(pts.into_iter().map(|p| (p, None)));
    line.append(&mut after);
    Ok(line)
}

/// The law's point where the line passes the chain's end `end` (0 or 1) between its points `q`
/// (whose sample is `from`) and `p`, by bisection. The foot on the chain runs on past the end along
/// the tangent there, at another rate than along a curved chain, so the law has a corner at the
/// end: a point straight between the samples to either side is off it. `None` where a point
/// between gives no ball.
fn passes(
    sample: &impl Fn(Vec3, Option<Vec3>) -> Result<Sampled>,
    ((q, q_past), from): (OnLine, HoldPoint),
    (p, p_past): OnLine,
    end: f64,
) -> Result<Option<HoldPoint>> {
    let below = from.position < end;
    let (mut a, mut b) = (0.0, 1.0);
    let mut found = None;
    for _ in 0..PASS_STEPS {
        let m = 0.5 * (a + b);
        let Ok(at) = sample(q + (p - q) * m, p_past.or(q_past))? else {
            return Ok(None);
        };
        if (at.position < end) == below {
            a = m;
        } else {
            b = m;
        }
        found = Some(HoldPoint {
            position: end,
            ..at
        });
    }
    Ok(found)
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

/// The surface of face `f`, as a copy no face owns: the closest point on a B-spline surface a
/// face owns is searched through that face's trims, which a surface alone does not reach.
fn face_surface(b: &Brep, f: FaceId) -> Result<Surface> {
    let mut surface = topo_face::surface(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?
        .clone_for_evaluation()?;
    let _ = surface.set_owner(None);
    Ok(surface)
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
        if let Some(curve) = topo_edge::evaluation_curve(b, e)? {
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

/// The points of the polyline `pts` and `n` more evenly along it by length, in order, none
/// nearer than [`SAME_POINT`] of its length to the one before (its ends always among them).
fn stations(pts: &[Vec3], n: usize) -> Vec<Vec3> {
    let mut along = vec![0.0];
    let mut total = 0.0;
    for w in pts.windows(2) {
        if let [a, b] = w {
            total += a.distance(*b);
        }
        along.push(total);
    }
    let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else {
        return Vec::new();
    };
    if total.is_nan() || total <= 0.0 || n < 2 {
        return vec![first, last];
    }
    let mut out = vec![first];
    let mut at_last = 0.0;
    let mut push = |at: f64, p: Vec3| {
        if at - at_last > SAME_POINT * total && total - at > SAME_POINT * total {
            out.push(p);
            at_last = at;
        }
    };
    let mut j = 1;
    for (w, span) in pts.windows(2).zip(along.windows(2)) {
        let ([a, b], [from, to]) = (w, span) else {
            continue;
        };
        #[allow(clippy::cast_precision_loss)]
        let even = |j: usize| total * j as f64 / (n - 1) as f64;
        while j + 1 < n && even(j) < *to {
            let t = ((even(j) - from) / (to - from)).clamp(0.0, 1.0);
            push(even(j), *a + (*b - *a) * t);
            j += 1;
        }
        push(*to, *b);
    }
    out.push(last);
    out
}

/// The stretch of the line `pts` over the surface of `on`: the points past an end of it
/// ([`Side3::past_end`]) left out, the line cut where it crosses the end; with whether its first
/// and its last end were so cut, or lie at the surface's end as they are. A line that leaves the surface and comes back is refused, and
/// one that never meets it.
fn on_surface(
    k: &Kernel,
    on: &Side3<'_>,
    pts: &[Vec3],
    slack: f64,
) -> Result<std::result::Result<OnSurface, HoldRefusal>> {
    let mut over = Vec::new();
    for p in pts {
        over.push(!on.past_end(k, *p, slack)?);
    }
    let (Some(from), Some(to)) = (over.iter().position(|o| *o), over.iter().rposition(|o| *o))
    else {
        return Ok(Err("the hold line is off its surface"));
    };
    if over.iter().take(to).skip(from).any(|o| !o) {
        return Ok(Err("the hold line leaves its surface and comes back"));
    }
    // the last point over the surface on the way from `inside`, over it, to `outside`
    let end = |inside: Vec3, outside: Vec3| -> Result<Vec3> {
        let (mut a, mut b) = (0.0, 1.0);
        for _ in 0..END_STEPS {
            let m = 0.5 * (a + b);
            if on.past_end(k, inside + (outside - inside) * m, slack)? {
                b = m;
            } else {
                a = m;
            }
        }
        Ok(inside + (outside - inside) * a)
    };
    let mut out: Vec<Vec3> = pts.iter().take(to + 1).skip(from).copied().collect();
    let length: f64 = pts.windows(2).fold(0.0, |sum, w| match w {
        [a, b] => sum + a.distance(*b),
        _ => sum,
    });
    let apart = SAME_POINT * length;
    if let (Some(&inside), Some(&outside)) = (pts.get(to), pts.get(to + 1)) {
        let cut = end(inside, outside)?;
        if cut.distance(inside) > apart {
            out.push(cut);
        }
    }
    if let (Some(&inside), Some(&outside)) =
        (pts.get(from), from.checked_sub(1).and_then(|i| pts.get(i)))
    {
        let cut = end(inside, outside)?;
        if cut.distance(inside) > apart {
            out.insert(0, cut);
        }
    }
    // whether the line carried on a little from `before` through its end `last` is past the end
    let to_end = |last: Option<&Vec3>, before: Option<&Vec3>| -> Result<bool> {
        let (Some(&last), Some(&before)) = (last, before) else {
            return Ok(false);
        };
        match (last - before).unitize() {
            Ok(on_from) => on.past_end(k, last + on_from * (TO_END / OFF_END * slack), slack),
            Err(_) => Ok(false),
        }
    };
    let ends = [
        from > 0 || to_end(pts.first(), pts.get(1))?,
        to + 1 < pts.len() || to_end(pts.last(), pts.iter().rev().nth(1))?,
    ];
    Ok(Ok((out, ends)))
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

/// One edge of the chain: its curve with the edge's own tolerance (`topo_edge::evaluation_curve`;
/// the curve a B-rep holds has none, and a B-spline's closest point needs one), its interval,
/// whether the chain runs it backwards, and its part of the law.
struct Part {
    curve: Curve,
    lo: f64,
    hi: f64,
    reversed: bool,
    from: f64,
    to: f64,
}

/// The position along the chain (its `parts`) of the foot of `c` on it,
/// and that foot: the edge whose nearest point is nearest, the position in proportion to its
/// parameter. Past an end of the chain (`c` ahead of the edge's end along its tangent there) the
/// position goes on, below 0 or above 1, by the distance over the chain's length `scale`.
fn position(k: &Kernel, parts: &[Part], c: Vec3, scale: f64) -> Result<Option<(f64, Vec3)>> {
    let mut best: Option<(f64, f64, Vec3)> = None;
    for (n, part) in parts.iter().enumerate() {
        let Part {
            ref curve,
            lo,
            hi,
            reversed,
            from,
            to,
        } = *part;
        // how far `c` lies past the edge's end at `t`, along its tangent out of the edge there
        let past = |t: f64, out: f64| -> Result<f64> {
            let d = curve.evaluate(k, t, 1, false, true)?;
            let (Some(&p), Some(&v)) = (d.first(), d.get(1)) else {
                return Ok(0.0);
            };
            let beyond = (c - p).dot(v) * out / v.length();
            Ok(if beyond.is_finite() {
                beyond.max(0.0)
            } else {
                0.0
            })
        };
        let t = curve_closest_point(k, curve, c)?.parameter.max(lo).min(hi);
        let foot = curve.evaluate_point(k, t)?;
        let d = foot.distance(c);
        let along = (t - lo) / (hi - lo);
        let along = if reversed { 1.0 - along } else { along };
        let mut s = from + along * (to - from);
        if along <= 0.0 && n == 0 {
            s -= past(t, if reversed { 1.0 } else { -1.0 })? / scale;
        } else if along >= 1.0 && n + 1 == parts.len() {
            s += past(t, if reversed { -1.0 } else { 1.0 })? / scale;
        }
        if best.is_none_or(|(bd, _, _)| d < bd) {
            best = Some((d, s, foot));
        }
    }
    Ok(best.map(|(_, s, foot)| (s, foot)))
}

/// The samples as a law from 0 to 1: in order of position (turned round if they run back), cut
/// where they pass an end and carried on to an end they stop short of (module docs). `cut` says
/// whether the line's first and last ends are where its surface ends: the round's section at the
/// chain's end is square to the chain, so where the chain meets the surface's side at an angle
/// the ball touches past that side, where there is no surface to hold it to. Where the line could
/// not be carried on past it ([`carried_on`]), the law is, straight, however far that end is.
fn ends(
    mut samples: Vec<HoldPoint>,
    mut cut: [bool; 2],
) -> std::result::Result<Vec<HoldPoint>, HoldRefusal> {
    if matches!((samples.first(), samples.last()), (Some(a), Some(b)) if a.position > b.position) {
        samples.reverse();
        cut.reverse();
    }
    if samples
        .windows(2)
        .any(|w| matches!(w, [a, b] if b.position <= a.position))
    {
        return Err("the hold line turns back along the chain");
    }
    // the point at `s`, straight between (or on from) the samples `a` and `b`
    let along = |a: HoldPoint, b: HoldPoint, s: f64| {
        let t = (s - a.position) / (b.position - a.position);
        HoldPoint {
            position: s,
            radius: a.radius + (b.radius - a.radius) * t,
            reach: a.reach + (b.reach - a.reach) * t,
        }
    };
    // a sample next to a point found at an end says nothing the end does not
    let at_end: Vec<f64> = samples
        .iter()
        .map(|p| p.position)
        .filter(|s| *s == 0.0 || *s == 1.0)
        .collect();
    samples.retain(|p| {
        at_end
            .iter()
            .all(|e| p.position == *e || (p.position - e).abs() > OFF_END)
    });
    let mut out: Vec<HoldPoint> = Vec::new();
    for (i, &p) in samples.iter().enumerate() {
        let next = samples.get(i + 1).copied();
        if p.position < 0.0 {
            if let Some(q) = next.filter(|q| q.position > 0.0) {
                out.push(along(p, q, 0.0));
            }
            continue;
        }
        if p.position > 1.0 {
            let before = i.checked_sub(1).and_then(|j| samples.get(j)).copied();
            if let Some(a) = before.filter(|a| a.position < 1.0) {
                out.push(along(a, p, 1.0));
            }
            break;
        }
        out.push(p);
    }
    let (Some(first), Some(last)) = (out.first().copied(), out.last().copied()) else {
        return Err("the hold line does not run along the chain");
    };
    if out.len() < 2 {
        return Err("the hold line does not run along the chain");
    }
    // the way the law runs at an end is read over a share of the chain, not between two samples
    // that may be as near as the cut fell to one of them
    let apart = |a: &HoldPoint, b: &HoldPoint| (a.position - b.position).abs() >= CARRY_SPAN;
    // the positions between 0 and `width`
    let carried = |width: f64| {
        (1..=CARRY_POINTS).map(move |i| width * f64::from(i) / f64::from(CARRY_POINTS + 1))
    };
    if first.position > 0.0 {
        if first.position > HOLD_END_SLACK && !cut[0] {
            return Err("the hold line stops short of the start of the chain");
        }
        let inner = out.iter().find(|p| apart(p, &first)).unwrap_or(&last);
        let inner = *inner;
        let mut law = vec![along(first, inner, 0.0)];
        if first.position <= HOLD_END_SLACK {
            out.retain(|p| p.position > first.position);
        } else {
            law.extend(carried(first.position).map(|t| along(first, inner, t)));
        }
        law.append(&mut out);
        out = law;
    }
    if last.position < 1.0 {
        if last.position < 1.0 - HOLD_END_SLACK && !cut[1] {
            return Err("the hold line stops short of the end of the chain");
        }
        let inner = out.iter().rev().find(|p| apart(p, &last)).unwrap_or(&first);
        let inner = *inner;
        if last.position >= 1.0 - HOLD_END_SLACK {
            out.pop();
        } else {
            let mut on: Vec<HoldPoint> = carried(1.0 - last.position)
                .map(|t| along(inner, last, 1.0 - t))
                .collect();
            on.reverse();
            out.append(&mut on);
        }
        out.push(along(inner, last, 1.0));
    }
    if out
        .iter()
        .any(|p| !(p.radius.is_finite() && p.radius > 0.0))
    {
        return Err("the hold line gives a radius that is not positive");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A polyline is read evenly by length and at its own points, its ends kept exactly.
    #[test]
    fn a_hold_line_is_read_evenly_and_at_its_own_points() {
        let pts = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(4.0, 0.0, 0.0),
        ];
        let xs: Vec<f64> = stations(&pts, 5).iter().map(|p| p.x).collect();
        assert_eq!(xs, vec![0.0, 1.0, 2.0, 3.0, 4.0]);
        let s = stations(&pts, 3);
        let xs: Vec<f64> = s.iter().map(|p| p.x).collect();
        assert_eq!(xs, vec![0.0, 1.0, 2.0, 4.0]);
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

    /// Points with no ball beyond a ball past the chain's end are cut with it, at either end; one
    /// next to the balls on the chain is a refusal. The line's length past each end is over the
    /// surface only.
    #[test]
    fn the_line_past_the_chain_may_have_no_ball() {
        let line = |positions: &[Option<f64>]| -> Vec<(OnLine, Sampled)> {
            let at = |s: &Option<f64>| {
                s.ok_or("no ball").map(|position| HoldPoint {
                    position,
                    radius: 1.0,
                    reach: 1.0,
                })
            };
            let xs = (0..).map(|i| Vec3::new(f64::from(i), 0.0, 0.0));
            xs.zip(positions).map(|(x, s)| ((x, None), at(s))).collect()
        };
        let kept = |positions: &[Option<f64>]| {
            balls(line(positions)).map(|b| b.iter().map(|(_, p)| p.position).collect::<Vec<_>>())
        };
        let both = [
            None,
            Some(-0.1),
            Some(0.2),
            Some(0.8),
            Some(1.1),
            None,
            Some(1.3),
        ];
        assert_eq!(kept(&both), Ok(vec![-0.1, 0.2, 0.8, 1.1]));
        assert_eq!(past_the_chain(&line(&both)), vec![(0.0, 2.0), (1.0, 3.0)]);
        let back = [Some(1.1), Some(0.8), Some(0.2)];
        assert_eq!(past_the_chain(&line(&back)), vec![(1.0, 1.0), (0.0, 0.0)]);
        assert!(kept(&[Some(0.2), Some(0.8), None, Some(1.1)]).is_err());
        assert!(kept(&[Some(0.2), None, Some(0.8)]).is_err());
        assert!(kept(&[None, Some(0.2), Some(0.8)]).is_err());
        assert!(kept(&[None, None]).is_err());
    }

    /// Samples past the ends are cut at 0 and 1; a short end within the slack is carried on;
    /// one further short, or a line turning back, is refused.
    #[test]
    fn the_law_runs_from_end_to_end() {
        let law_cut = |pts: &[(f64, f64)], cut: [bool; 2]| {
            let points = pts.iter().map(|&(position, radius)| HoldPoint {
                position,
                radius,
                reach: radius,
            });
            ends(points.collect(), cut).map(|law| {
                law.iter()
                    .map(|p| (p.position, p.radius))
                    .collect::<Vec<_>>()
            })
        };
        let law_of = |pts: &[(f64, f64)]| law_cut(pts, [false; 2]);
        let law = law_of(&[(-0.5, 1.0), (0.5, 2.0), (1.5, 3.0)]).unwrap();
        assert_eq!(law, vec![(0.0, 1.5), (0.5, 2.0), (1.0, 2.5)]);
        let law = law_of(&[(1.0, 3.0), (0.5, 2.0), (0.01, 1.02)]).unwrap();
        assert_eq!(law.first().map(|p| p.0), Some(0.0));
        assert!((law.first().unwrap().1 - 1.0).abs() < 1e-12);
        assert!(law_of(&[(0.1, 1.0), (1.0, 2.0)]).is_err());
        assert!(law_of(&[(0.0, 1.0), (0.9, 2.0)]).is_err());
        assert!(law_of(&[(0.0, 1.0), (0.6, 2.0), (0.4, 2.0), (1.0, 1.0)]).is_err());
        // a line its surface ended is carried on from either end, whichever way it runs
        let short = [(0.2, 1.2), (0.5, 1.5), (0.9, 1.9)];
        let back: Vec<(f64, f64)> = short.iter().rev().copied().collect();
        for (pts, cut) in [(&short[..], [true, true]), (&back[..], [true, true])] {
            let law = law_cut(pts, cut).unwrap();
            assert_eq!(law.len(), 5 + 2 * CARRY_POINTS as usize);
            assert!(law.windows(2).all(|w| w[0].0 < w[1].0), "{law:?}");
            for (position, radius) in law {
                assert!((radius - 1.0 - position).abs() < 1e-12);
            }
        }
        assert!(law_cut(&short, [true, false]).is_err());
        assert!(law_cut(&short, [false, true]).is_err());
        assert!(law_cut(&back, [true, false]).is_err());
    }
}
