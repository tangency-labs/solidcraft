//! The chamfer between a flat and the round side of a cone or a cylinder in closed form, as the
//! sections of a tool that cuts it: for an edge along which no ball's trace holds its sizes.
//!
//! Not upstream (solidcore's, tangency-labs/solidcraft#42377 and #43332). A flat cut on a tapered shaft
//! meets it along two edges, and a trace along one of them can end on the other. Nothing is traced
//! or solved here: each line of the chamfer follows from the angle about the axis alone.
//!
//! # The lines
//!
//! Along one straight line of the cone (its generator at an angle) the outward normal `n` is the same
//! all the way. With `m` the flat's outward normal, `d = n.m` and `S = sqrt(1 - d^2)`, the section square
//! to both faces has their tangents crossing at `M`, the contact `Q` on the cone the distance `c` asked
//! along it from `M`, and the contact `P` on the flat the distance `f` asked along it. `M` is on the
//! flat, so `Q` is `c S` in from it. How far in a point is grows evenly along the generator, so
//! that names one point `Q`, and then
//!
//! `M = Q + (m - d n) c / S`, `P = M - (n - d m) f / S`.
//!
//! These are the sections of a chamfer held at every station (`chamfer`'s setbacks): both contacts are
//! the distances asked from the same `M`, in the plane square to both faces.
//!
//! # The tool
//!
//! Each section of the tool is a triangle in that plane: the line `PQ` made longer at both ends, and
//! a corner past `M`. The line's ends are outside the part, one past the flat and one past the
//! cone's tangent plane, and so is the corner past both. So the two other sides are outside a part
//! that lies within the flat and the cone, and only the side through `PQ` cuts it. The sections run on
//! past both ends of the edge until all of each is past the face there. Where they would fold over
//! each other first, there is no tool: the chamfer meets another one, or doubles back, and is not this.
//!
//! A contact on the flat that is past the other edge is not on the face: that chamfer is too large, and has
//! no tool either.
//!
//! The angle goes by even steps of `asinh(tan)` from the line of the cone nearest the flat, where the two
//! edges would meet. Those are close together where the edge bends most and spread out where it
//! runs straight.

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_blend::chamfer::ChamferSize;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::Brep;

/// How much longer than `PQ` its line is at each end, as a part of it.
const OVERHANG: f64 = 0.1;

/// How far past `M` the third corner is, as a part of the distance from the middle of `PQ` to `M`.
const PAST_THE_CROSSING: f64 = 0.25;

/// How far past the face at an end of the edge the sections there are, as a part of `c + f`.
const PAST_THE_END: f64 = 0.05;

/// How many sections are past each end by that much.
const SECTIONS_PAST: usize = 2;

/// The edge's own length in steps, for finding how far the sections run on.
const EDGE_STEPS: f64 = 64.0;

/// The most steps past an end: four times the edge's own.
const MOST_PAST: usize = 256;

/// The steps from the first section to the last: the first of these that is close enough.
const STEPS: [usize; 3] = [64, 128, 256];

/// How far the loft through the tool's sections may be from the chamfer, as a part of what the part's points
/// are told apart by.
const OFF_THE_LINES: f64 = 0.1;

/// In how many steps the tool is gone along for the lines a chamfer made another way is held to
/// ([`OwnLines::between`]).
const LINES: usize = 48;

/// The least sine between the two faces' normals, and the least rate (a sine too) at which a generator
/// leaves the flat, for which a section is worked out: below, rounding moves it.
const LEAST_SINE: f64 = 1e-4;

/// A flat and a cone's or cylinder's side, and the distances asked along them.
#[derive(Debug, Clone, Copy)]
struct Supports {
    /// The point of the axis where the radius is `radius`.
    origin: Point3,
    axis: Vec3,
    radius: f64,
    /// How much the radius grows by a unit along the axis.
    slope: f64,
    /// Unit, square to the axis: from it to the line of the cone the angle is measured from.
    towards: Vec3,
    /// Square to `axis` and `towards`.
    across: Vec3,
    /// A point of the flat.
    flat: Point3,
    /// The flat's outward unit normal, `m`.
    normal: Vec3,
    /// The distance along the cone, `c`, and along the flat, `f`.
    sizes: [f64; 2],
}

/// The chamfer's section at one angle.
#[derive(Debug, Clone, Copy)]
struct Station {
    /// The contacts on the flat and on the cone, `P` and `Q`.
    feet: [Point3; 2],
    /// Where the tangents cross, `M`.
    cross: Point3,
    /// The unit normal of the section's plane.
    along: Vec3,
}

impl Station {
    /// The tool's triangle: the end of the chamfer's line past the flat, that past the cone, the corner.
    fn corners(&self) -> [Point3; 3] {
        let [p, q] = self.feet;
        let over = (q - p) * OVERHANG;
        let middle = p + (q - p) * 0.5;
        [
            p - over,
            q + over,
            self.cross + (self.cross - middle) * PAST_THE_CROSSING,
        ]
    }

    /// Whether all of `next` is on the side of this section that `along * sense` points to, and all of
    /// this is on the other side of `next`: the tool between them does not fold.
    fn before(&self, next: &Station, sense: f64) -> bool {
        next.corners()
            .iter()
            .all(|x| (*x - self.cross).dot(self.along) * sense > 0.0)
            && self
                .corners()
                .iter()
                .all(|x| (*x - next.cross).dot(next.along) * sense < 0.0)
    }
}

impl Supports {
    /// The angle's measure at `p`, a point of the edge; `None` a quarter turn or more from the line it is
    /// measured from.
    fn measure(&self, p: Point3) -> Option<f64> {
        let out = p - self.origin;
        let near = out.dot(self.towards);
        (near > 0.0).then(|| det::asinh(out.dot(self.across) / near))
    }

    /// The section at the measure `s` of the angle (module docs); `None` where there is none.
    fn at(&self, s: f64) -> Option<Station> {
        let [along_cone, along_flat] = self.sizes;
        let tan = det::sinh(s);
        let cos = 1.0 / det::hypot(1.0, tan);
        let out = self.towards * cos + self.across * (tan * cos);
        let n = (out - self.axis * self.slope) * (1.0 / det::hypot(1.0, self.slope));
        let m = self.normal;
        let d = n.dot(m);
        let sine = det::sqrt((1.0 - d * d).max(0.0));
        // the generator, by the way along the axis, and how far in from the flat its points are
        let foot = self.origin + out * self.radius;
        let way = self.axis + out * self.slope;
        let rate = -way.dot(m);
        if !(sine > LEAST_SINE && rate.abs() > LEAST_SINE) {
            return None;
        }
        let up = (along_cone * sine - (self.flat - foot).dot(m)) / rate;
        let radius = self.radius + self.slope * up;
        if !(radius > 0.0 && radius.is_finite()) {
            return None;
        }
        let on_cone = foot + way * up;
        let cross = on_cone + (m - n * d) * (along_cone / sine);
        let on_flat = cross - (n - m * d) * (along_flat / sine);
        Some(Station {
            feet: [on_flat, on_cone],
            cross,
            along: m.cross(n) * (1.0 / sine),
        })
    }

    /// Whether `p`, a point of the flat's plane, is on the flat of the part: within the cone.
    fn on_the_flat(&self, p: Point3) -> bool {
        let out = p - self.origin;
        let up = out.dot(self.axis);
        (out - self.axis * up).length() < self.radius + self.slope * up
    }

    /// Whether the chamfer's line stays on the flat between the measures `from` and `to`, by even steps,
    /// wherever it is not past one of `ends`: a point of each and the way out there.
    fn fits(&self, from: f64, to: f64, ends: [(Point3, Vec3); 2]) -> bool {
        let [steps, ..] = STEPS;
        (0..=steps).all(|i| {
            let s = from + (to - from) * (i as f64 / steps as f64);
            self.at(s).is_some_and(|here| {
                let [p, _] = here.feet;
                self.on_the_flat(p) || ends.iter().any(|(at, out)| (p - *at).dot(*out) > 0.0)
            })
        })
    }

    /// The measure of the last section past the end `from` of the edge, going by `step`: all of it, and
    /// of the one before, past the flat through `end` square to `out` by `clear`. `None` where the
    /// sections fold or end first.
    fn past(
        &self,
        from: f64,
        step: f64,
        sense: f64,
        end: (Point3, Vec3),
        clear: f64,
    ) -> Option<f64> {
        let (at, out) = end;
        let mut s = from;
        let mut last = self.at(s)?;
        let mut beyond = None;
        let mut met = 0;
        for _ in 0..MOST_PAST {
            let next = s + step;
            let Some(station) = self.at(next) else {
                break;
            };
            let follows = if step > 0.0 {
                last.before(&station, sense)
            } else {
                station.before(&last, sense)
            };
            if !follows {
                break;
            }
            (s, last) = (next, station);
            let out_by = |x: &Point3| (*x - at).dot(out);
            if station.corners().iter().all(|x| out_by(x) >= clear) {
                beyond = Some(s);
                met += 1;
                if met >= SECTIONS_PAST {
                    break;
                }
            }
        }
        beyond
    }

    /// The tool's sections between the measures `from` and `to`, close enough together that a cubic through
    /// them is within `tol` of the chamfer half way between, or `None`: where they fold, or where no
    /// number of steps tried is enough.
    fn sections(&self, from: f64, to: f64, sense: f64, tol: f64) -> Option<Vec<[Point3; 3]>> {
        for steps in STEPS {
            let measure = |i: f64| from + (to - from) * (i / steps as f64);
            let stations: Vec<Station> = (0..=steps)
                .map(|i| self.at(measure(i as f64)))
                .collect::<Option<_>>()?;
            let follow = |w: &[Station]| matches!(w, [a, b] if a.before(b, sense));
            if !stations.windows(2).all(follow) {
                return None;
            }
            let corners: Vec<[Point3; 3]> = stations.iter().map(Station::corners).collect();
            let mut off = 0.0_f64;
            for (i, w) in corners.windows(4).enumerate() {
                let &[a, b, c, d] = w else {
                    continue;
                };
                let half = self.at(measure(i as f64 + 1.5))?.corners();
                for ((((a, b), c), d), half) in a.iter().zip(b).zip(c).zip(d).zip(half) {
                    // the cubic through four even steps, at the middle
                    let cubic = ((b + c) * 9.0 - (*a + d)) * (1.0 / 16.0);
                    off = off.max(cubic.distance(half));
                }
            }
            if off <= tol {
                return Some(corners);
            }
        }
        None
    }
}

/// A chamfer by its own lines ([`own_lines`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OwnLines {
    /// The sections of the tool that cuts it: the corners of each triangle, the side from the first to
    /// the second being the chamfer. They go round alike, to the left seen from the last section.
    pub tool: Vec<[Point3; 3]>,
    /// The chamfer's lines at even steps of the angle, from the contact on the flat to that on the cone, where
    /// both are short of the faces at the ends.
    pub between: Vec<[Point3; 2]>,
    /// The smaller of the two distances asked.
    smaller: f64,
}

impl OwnLines {
    /// The contact on the flat, the middle and the contact on the cone of each of the lines
    /// [`Self::between`].
    #[must_use]
    pub fn marks(&self) -> Vec<Point3> {
        self.between
            .iter()
            .flat_map(|&[p, q]| [p, p + (q - p) * 0.5, q])
            .collect()
    }

    /// The length that is `part` of the smaller distance asked.
    #[must_use]
    pub fn part_of_the_smaller(&self, part: f64) -> f64 {
        part * self.smaller
    }
}

/// The outward normal at the end `v` of `e` of the one face there that is not in `own`; `None` where there
/// are more, or none.
fn end_normal(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    v: VertexId,
    own: [FaceId; 2],
) -> Result<Option<Vec3>> {
    let mut found: Option<(FaceId, Vec3)> = None;
    for x in vertex::edges(b, v, None)? {
        if x == e {
            continue;
        }
        let (start, _) = edge::start_end_vertices(b, x)?;
        let interval = b.edge(x)?.interval;
        let at = if start == Some(v) {
            interval.min()
        } else {
            interval.max()
        };
        for eu in b.edge(x)?.edgeuses.clone() {
            let Some(f) = eu1::face(b, eu)?.filter(|f| !own.contains(f)) else {
                continue;
            };
            match found {
                None => found = Some(outward(k, b, eu, at)?),
                Some((seen, _)) if seen == f => {}
                Some(_) => return Ok(None),
            }
        }
    }
    Ok(found.map(|(_, normal)| normal))
}

/// The chamfer of `e` by `size`, its first distance along `first`, by its own lines (module docs). A loft
/// of degree three through the tool's sections is within [`OFF_THE_LINES`] of the part's tolerance of
/// the chamfer.
///
/// `None` for a chamfer that is not this one: sizes that are not two distances, faces that are not a
/// flat and the outside of a cone or a cylinder, a straight or closed edge, a concave one (its
/// chamfer fills the corner, on the other side of both faces), one that goes a quarter turn
/// or more round the cone from where it is nearest the flat, an end where more than one other face
/// meets it or whose face looks back along it, a chamfer wider than the flat, or sections that fold
/// before they are past its ends.
/// Nothing here says that the part has no other material in the tool's way: the caller looks.
///
/// # Errors
///
/// Those of the topology reads and the evaluations.
pub fn own_lines(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    first: FaceId,
    size: ChamferSize,
) -> Result<Option<OwnLines>> {
    let ChamferSize::Distances([one, two]) = size else {
        return Ok(None);
    };
    let (Some(start), Some(end)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    if start == end {
        return Ok(None);
    }
    let middle = b.edge(e)?.interval.evaluate(0.5);
    let Some(curve) = b.edge(e)?.curve.as_ref() else {
        return Ok(None);
    };
    let at_middle = curve.evaluate_point(k, middle)?;
    let mut cone = None;
    let mut flat = None;
    for eu in b.edge(e)?.edgeuses.clone() {
        if eu1::face(b, eu)?.is_none() {
            return Ok(None);
        }
        let (f, normal) = outward(k, b, eu, middle)?;
        let Some(surface) = face2::surface(b, f)? else {
            return Ok(None);
        };
        match AnalyticSupport::of(surface).map(|a| a.implicit()) {
            Some(Implicit::Plane { origin, normal: n }) => {
                let n = n * n.dot(normal).signum();
                flat = Some((f, origin, n));
            }
            Some(Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            }) => {
                let out = at_middle - origin;
                // the outside of a round side only: a hole's wall looks at the axis
                if (out - axis * out.dot(axis)).dot(normal) <= 0.0 {
                    return Ok(None);
                }
                cone = Some((f, origin, axis, radius, tan_angle));
            }
            _ => return Ok(None),
        }
    }
    let (Some((on_cone, origin, axis, radius, slope)), Some((on_flat, flat, normal))) =
        (cone, flat)
    else {
        return Ok(None);
    };
    let sizes = if first == on_cone {
        [one, two]
    } else if first == on_flat {
        [two, one]
    } else {
        return Ok(None);
    };
    let square = normal - axis * normal.dot(axis);
    if square.length() <= LEAST_SINE {
        return Ok(None);
    }
    let mut towards = square.unitize()?;
    if (at_middle - origin).dot(towards) < 0.0 {
        towards = -towards;
    }
    let supports = Supports {
        origin,
        axis,
        radius,
        slope,
        towards,
        across: axis.cross(towards),
        flat,
        normal,
        sizes,
    };
    if is_concave_edge(k, b, e)? {
        return Ok(None);
    }
    let own = [on_cone, on_flat];
    let ends = [vertex::point(b, start)?, vertex::point(b, end)?];
    let (Some(out_start), Some(out_end)) = (
        end_normal(k, b, e, start, own)?,
        end_normal(k, b, e, end, own)?,
    ) else {
        return Ok(None);
    };
    // each end's face looks away from the edge
    let looks_away = |at: Point3, out: Vec3| (at - at_middle).dot(out) > 0.0;
    let [p, q] = ends;
    if !(looks_away(p, out_start) && looks_away(q, out_end)) {
        return Ok(None);
    }
    let (Some(from), Some(half), Some(to)) = (
        supports.measure(p),
        supports.measure(at_middle),
        supports.measure(q),
    ) else {
        return Ok(None);
    };
    if (half - from) * (to - half) <= 0.0 {
        return Ok(None);
    }
    // by rising measure
    let ((from, near), (to, far)) = if from < to {
        ((from, (p, out_start)), (to, (q, out_end)))
    } else {
        ((to, (q, out_end)), (from, (p, out_start)))
    };
    let (Some(low), Some(high)) = (supports.at(from), supports.at(to)) else {
        return Ok(None);
    };
    let sense = (high.cross - low.cross).dot(low.along).signum();
    let step = (to - from) / EDGE_STEPS;
    let clear = PAST_THE_END * (one + two);
    let (Some(from), Some(to)) = (
        supports.past(from, -step, sense, near, clear),
        supports.past(to, step, sense, far, clear),
    ) else {
        return Ok(None);
    };
    if !supports.fits(from, to, [near, far]) {
        return Ok(None);
    }
    let Some(mut tool) = supports.sections(from, to, sense, OFF_THE_LINES * b.tolerance()) else {
        return Ok(None);
    };
    // (the contacts lie on other lines of the cone than the edge at their height: on a slim cone all
    // those between the ends can be past the edge's own angles, so all the tool's are gone through)
    let short_of_the_ends = |x: &Point3| {
        [near, far]
            .iter()
            .all(|(at, out)| (*x - *at).dot(*out) < 0.0)
    };
    let between = (1..LINES)
        .filter_map(|i| supports.at(from + (to - from) * (i as f64 / LINES as f64)))
        .map(|here| here.feet)
        .filter(|feet| feet.iter().all(short_of_the_ends))
        .collect();
    // to the left about the way the sections go
    let left = tool
        .first()
        .is_some_and(|&[p, q, corner]| (q - p).cross(corner - p).dot(low.along) * sense > 0.0);
    if !left {
        // the same triangles from the other end of the chamfer's line
        for [p, q, _] in &mut tool {
            std::mem::swap(p, q);
        }
    }
    Ok(Some(OwnLines {
        tool,
        between,
        smaller: one.min(two),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cone about +Z of radius 9.4 at z = 0 and 7.1 at z = 13, the flat y = -6.2 cut on it, chamfered 1.1
    /// along the cone and 0.8 along the flat, at the edge on the side `side` of x.
    fn shaft(side: f64) -> Supports {
        Supports {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 9.4,
            slope: (7.1 - 9.4) / 13.0,
            towards: -Vec3::Y,
            across: Vec3::X * side,
            flat: Vec3::new(0.0, -6.2, 0.0),
            normal: -Vec3::Y,
            sizes: [1.1, 0.8],
        }
    }

    /// Where the edge is at the height `z`.
    fn edge_point(side: f64, z: f64) -> Point3 {
        let r = 9.4 + (7.1 - 9.4) * z / 13.0;
        Vec3::new(side * (r * r - 6.2 * 6.2).sqrt(), -6.2, z)
    }

    /// All along the edge, and the same on both: each contact is on its face, and as far from where the
    /// tangents cross as was asked, along its face.
    #[test]
    fn both_distances_are_kept_at_every_section_on_either_edge() {
        for side in [1.0, -1.0] {
            let s = shaft(side);
            for i in 0..=20 {
                let z = 13.0 * f64::from(i) / 20.0;
                let here = s.at(s.measure(edge_point(side, z)).unwrap()).unwrap();
                let [p, q] = here.feet;
                assert!((p.y + 6.2).abs() < 1e-12 && (here.cross.y + 6.2).abs() < 1e-12);
                let radius = 9.4 + s.slope * q.z;
                assert!((det::hypot(q.x, q.y) - radius).abs() < 1e-12);
                assert!((q.distance(here.cross) - 1.1).abs() < 1e-12);
                assert!((p.distance(here.cross) - 0.8).abs() < 1e-12);
                // square to the cone's normal at q, so along its tangent plane
                let n = Vec3::new(q.x / radius, q.y / radius, -s.slope);
                assert!((here.cross - q).dot(n).abs() < 1e-12);
                assert!(q.x * side > 0.0 && p.x * side > 0.0);
            }
        }
    }

    /// The sections run past both flat ends without folding, and only the chamfer's side of the tool is
    /// within the shaft: the other corners are outside the flat or the cone.
    #[test]
    fn the_tool_runs_past_both_ends_and_cuts_with_one_side_only() {
        let s = shaft(1.0);
        let [top, foot] = [13.0, 0.0].map(|z| edge_point(1.0, z));
        let (from, to) = (s.measure(top).unwrap(), s.measure(foot).unwrap());
        assert!(from < to);
        let along = s.at(from).unwrap().along;
        let sense = (foot - top).dot(along).signum();
        let step = (to - from) / EDGE_STEPS;
        let from = s.past(from, -step, sense, (top, Vec3::Z), 0.1).unwrap();
        let to = s.past(to, step, sense, (foot, -Vec3::Z), 0.1).unwrap();
        assert!(s.fits(from, to, [(top, Vec3::Z), (foot, -Vec3::Z)]));
        let sections = s.sections(from, to, sense, 1e-6).unwrap();
        assert!(sections.first().unwrap().iter().all(|x| x.z > 13.05));
        assert!(sections.last().unwrap().iter().all(|x| x.z < -0.05));
        for [p, q, corner] in sections {
            let past_cone = |x: Point3| det::hypot(x.x, x.y) - (9.4 + s.slope * x.z);
            assert!(p.y < -6.2 && corner.y < -6.2);
            assert!(past_cone(q) > 0.0 && past_cone(corner) > 0.0);
        }
    }

    /// The flat is 6.92 wide at its narrow end. A chamfer 6.5 along it fits there, one 7.5 along it goes
    /// past the other edge.
    #[test]
    fn a_chamfer_wider_than_the_flat_does_not_fit() {
        let mut s = shaft(1.0);
        let [top, foot] = [13.0, 0.0].map(|z| edge_point(1.0, z));
        let (from, to) = (s.measure(top).unwrap(), s.measure(foot).unwrap());
        let ends = [(top, Vec3::Z), (foot, -Vec3::Z)];
        for (along_flat, fits) in [(6.5, true), (7.5, false)] {
            s.sizes = [0.5, along_flat];
            assert_eq!(s.fits(from, to, ends), fits, "{along_flat}");
        }
    }

    /// A chamfer as wide as the narrow end of the flat meets the one on the other edge before it is past
    /// that end: no tool.
    #[test]
    fn sections_that_meet_the_other_edge_before_the_end_are_no_tool() {
        let mut s = shaft(1.0);
        s.sizes = [6.0, 6.0];
        let top = edge_point(1.0, 13.0);
        let foot = edge_point(1.0, 0.0);
        let (from, to) = (s.measure(top).unwrap(), s.measure(foot).unwrap());
        let step = (to - from) / EDGE_STEPS;
        let sense = (foot - top).dot(s.at(from).unwrap().along).signum();
        assert_eq!(s.past(from, -step, sense, (top, Vec3::Z), 0.1), None);
    }
}
