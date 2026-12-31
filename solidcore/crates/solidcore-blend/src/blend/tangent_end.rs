//! The plan of a chamfer along an edge whose two faces run smoothly into each other at an end: a
//! loft's corner edge from a rectangle's corner up to a circle, say, whose faces meet at about a
//! right angle at the foot and are one smooth wall at the circle
//! (tangency-labs/solidcraft#41179).
//!
//! Not upstream (solidcore's). The blend executives place a chamfer by a ball that touches both
//! faces' offsets. Held at its size at every station that ball grows toward such an end and, where
//! the faces are tangent, can touch them anywhere: its feet leave the station and the trace ends.
//! So the executives give the whole edge the offsets of its middle, too wide at the sharp end and
//! next to nothing at the smooth one.
//!
//! The distances themselves are as plain there as anywhere: on each face the point of the plane
//! square to the edge that lies the distance straight from it. This plan lays those feet out along
//! the edge, and a little past both its ends on the faces continued, as the sections of a tool:
//! each the triangle on the line through the two feet, carried on past both of them, with its apex
//! above the edge. An application skins the sections and takes the tool off the part.
//!
//! Deviations: none. No recursion.

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_section::setback_station::{setback_foot, EdgeJet};
use crate::blend::foot_blend::bead_end::read_edge_use;
use crate::curve::curve::Curve;
use crate::error::blend::trace::defect;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::query::curve_surface_gap::setback::{keeps_setback, Part};
use crate::query::face::p1::point_on_face;
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId};

const OP: &str = "blend::tangent_end";

/// The sine of the angle between two faces' normals up to which an end of an edge is taken as
/// smooth: far above the rounding of a unit normal, far below any corner that is chamfered.
const SMOOTH: f64 = 1e-6;
/// The least sine of that angle at the middle of the edge for it to be a corner there.
const CORNER: f64 = 1e-2;
/// How far the tool goes on past the feet, and its apex above the edge, in the larger distance.
const CLEAR: f64 = 0.5;
/// The most the tool is carried past an end of the edge, in the larger distance.
const FARTHEST: f64 = 8.0;
/// The least sine of the angle between the edge and the next edge of a face at its end.
const ALONG: f64 = 0.05;
/// The most spans of a tool's sections.
const MOST_SPANS: usize = 512;

/// How far a contact line may be off its distance, in the body's tolerance or its edge's own: the
/// edge lies that close to each of its two faces, and the tool's skin a tenth of it off the feet.
const PLACED: f64 = 2.0;

/// The tool that takes the chamfer of one edge.
#[derive(Clone, Debug)]
pub struct EdgeTool {
    /// Its sections in order along the edge, each a triangle: on the chamfer's line past the foot
    /// on the first face, past the foot on the second, and above the edge.
    pub sections: Vec<[Point3; 3]>,
    /// The chamfer's line at the middle of the edge: its middle, on the chamfer's face and on no
    /// other of the tool's, and its two feet, on that face where the chamfer has its size (another
    /// chamfer that overlaps it cuts one off).
    pub on_chamfer: [Point3; 3],
    /// Where a flat face stands across an end of the edge, the part going on behind it (a loft on
    /// a plate): a box behind that face past the whole tool, to take off the tool.
    pub stops: Vec<Stop>,
    /// The edge, as it was.
    edge: (Curve, Extent1d),
    /// The two faces' surfaces, continued past their sides, and the distance along each.
    supports: [(Surface, f64); 2],
}

impl EdgeTool {
    /// Whether the chamfer face `f` of `b`, made by this tool, is proved to have the distance asked
    /// along both faces of its edge: its contact lines (its edges that lie on one of the two
    /// surfaces and not on the other) each keep that distance from the edge at every point
    /// ([`keeps_setback`]), to within how closely `b` places them, and there is one on each.
    ///
    /// # Errors
    /// The kernel's errors reading the edges, dropping points on the surfaces and in the proof; a
    /// cancellation.
    pub fn keeps_its_size(&self, k: &Kernel, b: &Brep, f: FaceId) -> Result<bool> {
        let (leader, along) = &self.edge;
        let mut found = [false; 2];
        for e in face_p4::edges(b, f, None, false, None)? {
            let record = b.edge(e)?;
            let Some(curve) = record.curve.as_ref() else {
                return Ok(false);
            };
            let near = b.tolerance().max(record.tolerance);
            let mut on = [true; 2];
            for part in [0.25, 0.5, 0.75] {
                let p = curve.evaluate_point(k, record.interval.evaluate(part))?;
                for (on, (surface, _)) in on.iter_mut().zip(&self.supports) {
                    let all = surface.natural_uv_domain_with_nurb(k)?;
                    let d =
                        surface.drop_point::<NoObject>(k, p, &all, &DropPointOptions::default())?;
                    *on = *on && d.success && d.gap <= near;
                }
            }
            if on == [true; 2] {
                continue;
            }
            for ((found, on), (_, distance)) in found.iter_mut().zip(on).zip(&self.supports) {
                if !on {
                    continue;
                }
                let line = Part {
                    curve,
                    range: [record.interval.min(), record.interval.max()],
                };
                let edge = Part {
                    curve: leader,
                    range: [along.min(), along.max()],
                };
                if !keeps_setback(k, line, edge, *distance, PLACED * near)? {
                    return Ok(false);
                }
                *found = true;
            }
        }
        Ok(found == [true; 2])
    }
}

/// A box with a corner at the origin and its sides along the axes, and where it goes.
#[derive(Clone, Copy, Debug)]
pub struct Stop {
    /// The lengths of its sides.
    pub sides: [f64; 3],
    /// The transform that puts it in place, a row each for where the three axes and the origin
    /// go.
    pub place: [[f64; 4]; 4],
}

impl Stop {
    /// The box behind the flat face with the unit normal `normal` out of the part, `x` and `y`
    /// along it, that hides everything there up to `far` from `at` on it.
    fn behind([at, x, y, normal]: [Vec3; 4], far: f64) -> Self {
        let corner = at - (x + y + normal) * (2.0 * far);
        Self {
            sides: [4.0 * far, 4.0 * far, 2.0 * far],
            place: [
                [x.x, x.y, x.z, 0.0],
                [y.x, y.y, y.z, 0.0],
                [normal.x, normal.y, normal.z, 0.0],
                [corner.x, corner.y, corner.z, 1.0],
            ],
        }
    }
}

/// An end of the edge on one of its faces ([`end_on`]).
struct EndOn {
    /// How far past the edge's end the chamfer's line leaves the face (short of it, negative).
    leaves: f64,
    /// The face across the end, where the part goes on behind it, and its normal.
    behind: Option<(FaceId, Vec3)>,
}

/// One of the two faces of the edge.
struct Support {
    face: FaceId,
    /// The face's surface, continued past its sides.
    surface: Surface,
    /// The distance along it.
    distance: f64,
    /// The sign that turns `normal x tangent` into the face.
    into: f64,
    /// The sign that turns the surface's normal out of the material.
    out: f64,
}

/// A foot of the chamfer: the point, its parameters and those of the edge's point on the face.
#[derive(Clone, Copy)]
struct Foot {
    at: Point3,
    root: Point2,
    out: Vec3,
}

/// A station of the edge: its parameter, its point, and the chamfer's foot on each face.
type Station = (f64, Point3, [Foot; 2]);

/// The edge's curve, carried on past its ends by its derivatives there.
struct Leader {
    ends: [(f64, [Vec3; 4]); 2],
    curve: Curve,
}

impl Leader {
    /// The point and the unit tangent at `t`.
    fn at(&self, k: &Kernel, t: f64) -> Result<Option<(Point3, Vec3)>> {
        let [(lo, first), (hi, last)] = &self.ends;
        let (point, along) = if t < *lo {
            carried(first, t - lo)
        } else if t > *hi {
            carried(last, t - hi)
        } else {
            let d = self.curve.evaluate(k, t, 1, true, true)?;
            match d.as_slice() {
                [p, d, ..] => (*p, *d),
                _ => return Err(defect(OP, "a curve evaluated to order 1 has a derivative")),
            }
        };
        Ok(unit(along).map(|tangent| (point, tangent)))
    }
}

/// The point and derivative `by` along from where a curve has the point and derivatives `d`.
fn carried(d: &[Vec3; 4], by: f64) -> (Point3, Vec3) {
    let [p, d1, d2, d3] = *d;
    (
        p + (d1 + (d2 * 0.5 + d3 * (by / 6.0)) * by) * by,
        d1 + (d2 + d3 * (0.5 * by)) * by,
    )
}

/// `v` at length 1; `None` for no length.
fn unit(v: Vec3) -> Option<Vec3> {
    let l = v.length();
    (l.is_finite() && l > 0.0).then(|| v * (1.0 / l))
}

/// The point, the two first derivatives and the normal of `s` at `uv`.
fn frame(k: &Kernel, s: &Surface, uv: Point2) -> Result<Option<(Point3, Vec3, Vec3, Vec3)>> {
    let d = s.evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
    let of = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
    let (Some(p), Some(du), Some(dv)) = (of(0, 0), of(1, 0), of(0, 1)) else {
        return Err(defect(
            OP,
            "a surface evaluated to order 1 has its first derivatives",
        ));
    };
    Ok(unit(du.cross(dv)).map(|n| (p, du, dv, n)))
}

/// The step in the parameters that moves `along` on the surface, in its tangent plane.
fn step(du: Vec3, dv: Vec3, along: Vec3) -> Option<Point2> {
    let (a, b, c) = (du.dot(du), du.dot(dv), dv.dot(dv));
    let (p, q) = (along.dot(du), along.dot(dv));
    let det = a * c - b * b;
    (det > 0.0).then(|| Point2::new((p * c - q * b) / det, (q * a - p * b) / det))
}

impl Support {
    /// The foot at the edge's point `e` with the edge's unit tangent `t`: the point of the face in
    /// the plane through `e` square to `t`, the distance straight from `e` on the face's side.
    /// `near` starts the search for `e` on the face. `None` where there is none.
    fn foot(&self, k: &Kernel, e: Point3, t: Vec3, near: Point2) -> Result<Option<Foot>> {
        let mut root = near;
        let mut settled = false;
        for _ in 0..30 {
            let Some((p, du, dv, _)) = frame(k, &self.surface, root)? else {
                return Ok(None);
            };
            let Some(by) = step(du, dv, e - p) else {
                return Ok(None);
            };
            root = Point2::new(root.x + by.x, root.y + by.y);
            if (du * by.x + dv * by.y).length() <= 1e-10 * self.distance {
                settled = true;
                break;
            }
        }
        let Some((_, du, dv, n)) = frame(k, &self.surface, root)? else {
            return Ok(None);
        };
        let Some(into) = unit(n.cross(t) * self.into).filter(|_| settled) else {
            return Ok(None);
        };
        let Some(by) = step(du, dv, into * self.distance) else {
            return Ok(None);
        };
        let start = Point2::new(root.x + by.x, root.y + by.y);
        let edge = EdgeJet {
            point: e,
            d1: t,
            d2: Vec3::ZERO,
        };
        let foot = setback_foot(k, &self.surface, &edge, self.distance, start)?;
        Ok(foot
            .filter(|foot| (foot.point - e).dot(into) > 0.0)
            .map(|foot| Foot {
                at: foot.point,
                root,
                out: n * self.out,
            }))
    }
}

/// Whether edge `e` of `b` is an open one between two faces that run smoothly into each other at
/// one of its ends or at both. `b` is only read.
///
/// # Errors
/// The kernel's errors reading and evaluating the edge and its faces.
pub fn runs_smooth(k: &Kernel, b: &Brep, e: EdgeId) -> Result<bool> {
    let faces = edge::faces(b, e, None)?;
    let (start, end) = edge::start_end_vertices(b, e)?;
    if faces.len() != 2 || start == end {
        return Ok(false);
    }
    let mut uses = Vec::new();
    for face in faces {
        for &used in &b.edge(e)?.edgeuses {
            if eu1::face(b, used)? == Some(face) {
                uses.push(used);
                break;
            }
        }
    }
    let &[u0, u1] = uses.as_slice() else {
        return Ok(false);
    };
    let interval = b.edge(e)?.interval;
    for t in [interval.min(), interval.max()] {
        let (_, n0, _) = read_edge_use(k, b, u0, t)?;
        let (_, n1, _) = read_edge_use(k, b, u1, t)?;
        if let (Some(n0), Some(n1)) = (unit(n0), unit(n1)) {
            // the two uses may be of either side of their faces: parallel is smooth or folded,
            // which the corner's middle and its convexity tell apart
            if n0.cross(n1).length() <= SMOOTH {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The end of the edge at `t` (`outward` its direction there, out of the edge) on the face of
/// `used`, for the distance `distance`: where the chamfer's line meets the
/// face's next edge, that edge taken as straight, and what is across that edge. `None` where the
/// next edge runs along this one.
fn end_on(
    k: &Kernel,
    b: &mut Brep,
    used: EdgeuseId,
    t: f64,
    outward_along: Vec3,
    distance: f64,
) -> Result<Option<EndOn>> {
    let options = BinormalOptions::default();
    let corner = evaluate_binormal(k, b, used, t, false, &options)?.point;
    let mut nearest: Option<(f64, Vec3, EdgeuseId, f64)> = None;
    for next in [eu1::cw_edgeuse(b, used)?, eu1::ccw_edgeuse(b, used)?] {
        let Some(next) = next else {
            return Ok(None);
        };
        let Some(e) = eu1::edge(b, next)? else {
            return Ok(None);
        };
        let record = b.edge(e)?;
        let Some(curve) = record.curve.as_ref() else {
            return Ok(None);
        };
        for (at, sign) in [(record.interval.min(), 1.0), (record.interval.max(), -1.0)] {
            let d = curve.evaluate(k, at, 1, true, true)?;
            if let [p, d, ..] = d.as_slice() {
                let gap = p.distance(corner);
                if nearest.is_none_or(|(least, ..)| gap < least) {
                    nearest = Some((gap, *d * sign, next, at));
                }
            }
        }
    }
    let Some((_, away, next, at)) = nearest else {
        return Ok(None);
    };
    let Some(away) = unit(away) else {
        return Ok(None);
    };
    let along = away.dot(outward_along);
    let across = (away - outward_along * along).length();
    if across < ALONG {
        return Ok(None);
    }
    let behind = match eu1::radial(b, next)? {
        Some(mate) => {
            let (face, normal) = outward(k, b, mate, at)?;
            (normal.dot(outward_along) < 0.0).then_some((face, normal))
        }
        None => None,
    };
    Ok(Some(EndOn {
        leaves: distance * along / across,
        behind,
    }))
}

/// The tool that takes the chamfer of `distances` along the open edge `e` between two faces that
/// meet in a convex corner off `b`. `first` is the face the first distance is along (any where the
/// two are the same). `None` for any other edge, and where the faces have no room for it.
///
/// # Errors
/// The kernel's errors reading and evaluating the edge and its faces; a cancellation.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    first: Option<FaceId>,
    distances: [f64; 2],
) -> Result<Option<EdgeTool>> {
    let (start, end) = edge::start_end_vertices(b, e)?;
    if start == end || edge::faces(b, e, None)?.len() != 2 {
        return Ok(None);
    }
    let Some(u0) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(None);
    };
    let Some(u1) = eu1::radial(b, u0)? else {
        return Ok(None);
    };
    let interval = b.edge(e)?.interval;
    let (lo, hi) = (interval.min(), interval.max());
    let options = BinormalOptions::default();
    // a convex corner at the middle of the edge
    let middle = interval.evaluate(0.5);
    let sides = [
        evaluate_binormal(k, b, u0, middle, false, &options)?,
        evaluate_binormal(k, b, u1, middle, false, &options)?,
    ];
    let [side0, _] = &sides;
    let normals = [outward(k, b, u0, middle)?.1, outward(k, b, u1, middle)?.1];
    let [n0, n1] = normals;
    if n0.cross(n1).length() < CORNER || side0.binormal.dot(n1) >= 0.0 {
        return Ok(None);
    }

    let Some(curve) = b.edge(e)?.curve.clone() else {
        return Ok(None);
    };
    let derivatives = |t: f64| -> Result<(f64, [Vec3; 4])> {
        let d = curve.evaluate(k, t, 3, true, true)?;
        match d.as_slice() {
            &[p, d1, d2, d3, ..] => Ok((t, [p, d1, d2, d3])),
            _ => Err(defect(
                OP,
                "a curve evaluated to order 3 has three derivatives",
            )),
        }
    };
    let ends = [derivatives(lo)?, derivatives(hi)?];
    let leader = Leader { ends, curve };
    let widest = distances.iter().copied().fold(0.0, f64::max);

    // the distances in the order of the edge uses' faces; a first face that is neither has none
    let face0 = eu1::face(b, u0)?;
    if first.is_some() && first != face0 && first != eu1::face(b, u1)? {
        return Ok(None);
    }
    let [d0, d1] = distances;
    let distances = if first.is_some() && first != face0 {
        [d1, d0]
    } else {
        [d0, d1]
    };

    // how far past each end the tool must go for the chamfer to leave the part whole
    let mut past = [0.0; 2];
    // and how far from it the feet are sure to be on the faces
    let mut inside = [0.0; 2];
    let mut stops = Vec::new();
    let lengths = past.iter_mut().zip(&mut inside);
    for (((past, inside), &(t, d)), sign) in lengths.zip(&leader.ends).zip([-1.0, 1.0]) {
        let [end, along, ..] = d;
        let Some(out) = unit(along * sign) else {
            return Ok(None);
        };
        let mut behind = Vec::new();
        for (used, distance) in [u0, u1].into_iter().zip(distances) {
            let Some(on) = end_on(k, b, used, t, out, distance)? else {
                return Ok(None);
            };
            *past = on.leaves.max(*past);
            *inside = on.leaves.abs().max(*inside);
            behind.extend(on.behind);
        }
        *past = 1.25 * *past + CLEAR * widest;
        *inside = 1.25 * *inside + CLEAR * widest;
        if *past > FARTHEST * widest {
            return Ok(None);
        }
        // one flat face across both: the chamfer ends on it. Behind any other face the tool would
        // cut on into the part, so there is no plan
        match behind.as_slice() {
            [] => {}
            &[(face, normal), (other, _)] if face == other => {
                let flat = b
                    .face(face)?
                    .surface
                    .as_ref()
                    .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
                if !flat {
                    return Ok(None);
                }
                let [normal, x, y] = normal.make_unit_ortho_vectors(None)?;
                stops.push([end, x, y, normal]);
            }
            _ => return Ok(None),
        }
    }

    let mut supports = Vec::new();
    let mut near = Vec::new();
    for ((used, distance), (at, normal_out)) in [u0, u1]
        .into_iter()
        .zip(distances)
        .zip(sides.iter().zip(normals))
    {
        let Some(face) = eu1::face(b, used)? else {
            return Ok(None);
        };
        let Some(surface) = b.face(face)?.surface.as_ref() else {
            return Ok(None);
        };
        let reach = past.iter().copied().fold(0.0, f64::max) + 2.0 * widest;
        let surface = surface
            .extended_sides(k, &BoxSide::ALL, Continuity::Natural, reach)?
            .surface;
        let (Some((_, _, _, normal)), Some((_, tangent))) =
            (frame(k, &surface, at.uv)?, leader.at(k, middle)?)
        else {
            return Ok(None);
        };
        supports.push(Support {
            face,
            surface,
            distance,
            into: normal.cross(tangent).dot(at.binormal).signum(),
            out: normal.dot(normal_out).signum(),
        });
        near.push(at.uv);
    }
    let edge = (leader.curve.clone(), interval);
    let ([s0, s1], &[near0, near1]) = (supports.as_slice(), near.as_slice()) else {
        return Err(defect(OP, "an edge between two faces has two supports"));
    };

    // the parameters the sections run over, past each end by its length
    let [(_, [_, before, ..]), (_, [_, after, ..])] = &leader.ends;
    let [past_lo, past_hi] = past;
    let from = lo - past_lo / before.length();
    let to = hi + past_hi / after.length();

    // the feet at `n + 1` stations, from the middle out both ways so each starts from its
    // neighbour's place on the faces
    let feet = |n: usize| -> Result<Option<Vec<Station>>> {
        let half = n / 2;
        let mut out = Vec::new();
        let at = |i: usize, near: [Point2; 2]| -> Result<Option<Station>> {
            k.check_cancelled(OP)?;
            let t = from + (to - from) * (i as f64 / n as f64);
            let Some((e, tangent)) = leader.at(k, t)? else {
                return Ok(None);
            };
            let [a, c] = near;
            Ok(
                match (s0.foot(k, e, tangent, a)?, s1.foot(k, e, tangent, c)?) {
                    (Some(a), Some(c)) => Some((t, e, [a, c])),
                    _ => None,
                },
            )
        };
        let mut start = [near0, near1];
        for i in (0..=half).rev() {
            let Some(s) = at(i, start)? else {
                return Ok(None);
            };
            start = s.2.map(|f| f.root);
            out.push(s);
        }
        out.reverse();
        let Some(mid) = out.last() else {
            return Ok(None);
        };
        start = mid.2.map(|f| f.root);
        for i in half + 1..=n {
            let Some(s) = at(i, start)? else {
                return Ok(None);
            };
            start = s.2.map(|f| f.root);
            out.push(s);
        }
        Ok(Some(out))
    };
    // as many spans as a cubic through every other station needs to pass the ones between: one
    // through them all is some sixteen times closer
    let close = 0.1 * b.tolerance();
    let mut spans = 32;
    let stations = loop {
        let Some(stations) = feet(spans)? else {
            return Ok(None);
        };
        let passed = |side: usize| {
            stations.windows(7).step_by(2).all(|w| {
                match [0, 2, 3, 4, 6].map(|i| w.get(i).and_then(|s| s.2.get(side))) {
                    [Some(a), Some(b), Some(at), Some(c), Some(d)] => {
                        let cubic = (b.at + c.at) * (9.0 / 16.0) - (a.at + d.at) * (1.0 / 16.0);
                        cubic.distance(at.at) <= close
                    }
                    _ => false,
                }
            })
        };
        if passed(0) && passed(1) {
            break stations;
        }
        spans *= 2;
        if spans > MOST_SPANS {
            return Ok(None);
        }
    };

    // away from the ends the feet are on the two faces themselves
    let [inside_lo, inside_hi] = inside;
    let inner = [
        lo + inside_lo / before.length(),
        hi - inside_hi / after.length(),
    ];
    let tolerance = b.tolerance();
    for (i, (t, _, feet)) in stations.iter().enumerate() {
        // a sixteenth of the edge apart
        if i.checked_rem(spans / 16) != Some(0) || *t < inner[0] || *t > inner[1] {
            continue;
        }
        for (foot, support) in feet.iter().zip([s0, s1]) {
            if point_on_face(k, b, support.face, foot.at, tolerance)?.is_none() {
                return Ok(None);
            }
        }
    }

    let mut sections = Vec::new();
    let mut on_chamfer = None;
    for (i, (_, e, [a, c])) in stations.iter().enumerate() {
        let (Some(line), Some(above)) = (unit(c.at - a.at), unit(a.out + c.out)) else {
            return Ok(None);
        };
        let on = line * (CLEAR * widest);
        sections.push([a.at - on, c.at + on, *e + above * (CLEAR * widest)]);
        if i == spans / 2 {
            on_chamfer = Some([(a.at + c.at) * 0.5, a.at, c.at]);
        }
    }
    let stops = stops
        .into_iter()
        .map(|stop| {
            let [at, ..] = stop;
            let points = sections.iter().flatten();
            Stop::behind(stop, points.fold(0.0, |far, p| p.distance(at).max(far)))
        })
        .collect();
    Ok(on_chamfer.map(|on_chamfer| EdgeTool {
        sections,
        on_chamfer,
        stops,
        edge,
        supports: [s0, s1].map(|s| (s.surface.clone(), s.distance)),
    }))
}
