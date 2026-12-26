//! What closes the holes in a flat face whose end a hole cuts, and what opens them again.
//!
//! Not upstream (solidcraft#41110). A round at the foot of a wall lower than itself rolls on over
//! the wall's top edge. A hole that cuts that edge leaves it in pieces, and the blend refuses to
//! roll from one to the next. The round is the one the wall has without the hole, less the hole:
//! so an application closes the holes with thin plugs under the wall's face ([`BittenEnd::plugs`]),
//! makes the blend, and cuts the holes ([`BittenEnd::holes`]) out of what it adds.
//!
//! This module reads both off the solid, from the exact surfaces beside the face: a plug is a
//! slab under the face cut at the plane the wall's top lies in; a hole is what lies on the hole's
//! side of every wall that meets the face at its mouth, or, where the mouth is made of lines and
//! arcs that no such corner of walls describes (a slot with round ends), the mouth itself carried
//! along the face's normal.
//!
//! A face may also run on smoothly into a round of its end (solidcraft#39988). A hole over the line
//! between the two has its mouth on both, and its plug follows both: a strip under the face that
//! turns down with the round, past the hole's far rim there. A hole in that round alone is
//! closed by a strip under the round only.

use crate::blend::carried_face::{plane_normal, CarriedFace};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::geom::vector2d::Point2;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::prism::profile::{Loop2, Region2, Seg2};
use crate::query::api_queries::face_get_boundary_loops;
use crate::query::face::p1::point_on_face;
use crate::surface::cone::Cone;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{edge, EdgeId, FaceId};
use crate::{Brep, Kernel, Point3, Result, Vec3};
use std::f64::consts::TAU;

/// A solid as a region of a plane swept along the plane's normal.
#[derive(Debug, Clone, PartialEq)]
pub struct Prism {
    /// The origin of the plane's frame.
    pub origin: Point3,
    /// Its first unit direction.
    pub x: Vec3,
    /// Its second; the region is swept along `x` × `y`.
    pub y: Vec3,
    /// The region.
    pub region: Region2,
    /// Where along the normal the prism starts and ends.
    pub depth: [f64; 2],
}

/// The holes in a flat face that ends before a round's contact line, one of which cuts that end
/// ([`bitten_end`]). Each solid is what all its prisms have in common.
#[derive(Debug, Clone, PartialEq)]
pub struct BittenEnd {
    /// The thin solids under the face that close its holes: on the body with these joined to it
    /// the face runs on to a whole straight end.
    pub plugs: Vec<Vec<Prism>>,
    /// The holes, carried on out of the face past anything a round there adds. `None` where the
    /// walls of one are not read: a countersink, or a wall that is no plane and no cylinder.
    pub holes: Option<Vec<Vec<Prism>>>,
}

/// How thick a plug is, as a share of how long the face is from the edge to its end: thick enough
/// for the booleans, and thin beside the part.
const PLUG: f64 = 0.05;

/// How far short of the contact line, as a share of its distance from the edge, a face may end and
/// still hold it.
const HOLDS: f64 = 1e-6;

/// How far a plug reaches past its hole to either side, as a share of the hole's own width.
const BESIDE: f64 = 0.1;

/// The least cosine between the edge and the line the face ends on.
const FACING: f64 = 0.5;

/// How many points each edge is read at.
const SAMPLES: u32 = 16;

/// An edge of the face, in the frame of its slab, in the order of its loop.
#[derive(Clone)]
struct Side {
    edge: EdgeId,
    /// The face it is read on.
    face: FaceId,
    /// Points along it, its two ends included.
    space: Vec<Point3>,
    /// The same over the face's plane.
    points: Vec<Point2>,
    straight: bool,
}

impl Side {
    fn start(&self) -> Point2 {
        self.points.first().copied().unwrap_or_default()
    }

    fn end(&self) -> Point2 {
        self.points.last().copied().unwrap_or_default()
    }

    fn middle(&self) -> Option<Point3> {
        self.space.get(self.space.len() / 2).copied()
    }
}

/// A hole's mouth on the face: its sides in turn, and a point the hole holds.
struct Mouth {
    sides: Vec<Side>,
    inside: Point3,
    /// Whether it cuts the end of the face: its first side starts there and its last ends there.
    open: bool,
    /// Whether it lies across the line between the face and the round of its end: its edges on that
    /// round are then the last of `sides`.
    on_round: bool,
}

/// The line a face ends on, and what ends it there.
struct End {
    at: Point2,
    dir: Point2,
    past: Past,
}

/// What a face ends in.
enum Past {
    /// A plane, by its direction out of the solid.
    Plane(Vec3),
    /// A round that the face runs into smoothly and that turns down from it: a point of its axis
    /// and its radius.
    Round(Point3, f64),
}

/// The face beyond one piece of a face's end.
#[derive(Clone, Copy)]
enum Beyond {
    Plane(Vec3),
    Round(Point3, Vec3, f64),
}

fn length(p: Point2) -> f64 {
    crate::math::det::hypot(p.x, p.y)
}

fn cross(a: Point2, b: Point2) -> f64 {
    a.x * b.y - a.y * b.x
}

fn rectangle([x0, x1]: [f64; 2], [y0, y1]: [f64; 2]) -> Region2 {
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Point2::new(x, y));
    Region2 {
        outer: polygon(&corners),
        holes: Vec::new(),
    }
}

fn polygon(points: &[Point2]) -> Loop2 {
    let next = points.iter().skip(1).chain(points.first());
    let segs = points.iter().zip(next);
    Loop2 {
        segs: segs.map(|(&a, &b)| Seg2::Line { a, b }).collect(),
    }
}

/// The region of `outline`, turned to the left.
fn region(outline: Loop2) -> Result<Region2> {
    let right = outline.signed_area()?.sign() == Some(false);
    Ok(Region2 {
        outer: if right { outline.reversed() } else { outline },
        holes: Vec::new(),
    })
}

/// Two unit directions square to the unit vector `z`, with `x` × `y` = `z`.
fn frame_about(z: Vec3) -> Result<(Vec3, Vec3)> {
    let least = if z.x.abs() <= z.y.abs() && z.x.abs() <= z.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if z.y.abs() <= z.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let x = z.cross(least).unitize()?;
    Ok((x, z.cross(x)))
}

/// What lies within `reach` of `at` on the side of the plane through it that the unit vector
/// `out` points away from.
fn behind(at: Point3, out: Vec3, reach: f64) -> Result<Prism> {
    let (x, y) = frame_about(out)?;
    Ok(Prism {
        origin: at,
        x,
        y,
        region: rectangle([-reach, reach], [-reach, reach]),
        depth: [-reach, 0.0],
    })
}

/// The cylinder that `face` lies on: a point of its axis, the axis and the radius. As the surface
/// says, or as the net of one that says nothing shows (a boolean may leave a drilled wall as its
/// exact net alone).
fn cylinder_of(k: &Kernel, b: &Brep, face: FaceId) -> Result<Option<(Point3, Vec3, f64)>> {
    let Some(surface) = b.face(face)?.surface.as_ref() else {
        return Ok(None);
    };
    let named = |support: Option<AnalyticSupport>| match support {
        Some(AnalyticSupport::Cylinder { placement, radius }) => {
            Some((placement.origin(), placement.z_axis(), radius))
        }
        _ => None,
    };
    if let Some(found) = named(AnalyticSupport::of(surface)) {
        return Ok(Some(found));
    }
    let made;
    let net = match surface.kind() {
        SurfaceKind::BSpline(net) => net,
        SurfaceKind::SurfOfExtrusion(extrusion) => {
            made = extrusion.base_with_nurb(k)?;
            &made
        }
        _ => return Ok(None),
    };
    // a net the reader can't tell is no cylinder
    let read = Cone::is_nurb_surface_cylinder(k, net, 1.0).ok().flatten();
    Ok(read.and_then(|c| named(AnalyticSupport::of(&Surface::from(c)))))
}

/// The face's frame and what the readings below share.
struct Reading<'a> {
    c: &'a CarriedFace,
    up: Vec3,
    /// How near a point must lie to a surface to be on it.
    tol: f64,
    /// Past anything the round adds.
    reach: f64,
}

impl Reading<'_> {
    fn flat(&self, p: Point3) -> Point2 {
        let d = p - self.c.origin;
        Point2::new(d.dot(self.c.along), d.dot(self.c.across))
    }

    fn point(&self, p: Point2) -> Point3 {
        self.c.origin + self.c.along * p.x + self.c.across * p.y
    }

    fn vector(&self, p: Point2) -> Vec3 {
        self.c.along * p.x + self.c.across * p.y
    }

    /// How far `p` lies from the edge's line, over the face.
    fn off_edge(&self, p: Point2) -> f64 {
        -self.c.other_side * p.y
    }

    fn side(
        &self,
        k: &Kernel,
        b: &Brep,
        face: FaceId,
        e: EdgeId,
        way: OrientType,
    ) -> Result<Option<Side>> {
        let Some(curve) = b.edge(e)?.curve.as_ref() else {
            return Ok(None);
        };
        let span = edge::interval(b, e)?;
        let mut space = Vec::new();
        for i in 0..=SAMPLES {
            let t = f64::from(i) / f64::from(SAMPLES);
            let t = if way == OrientType::Same { t } else { 1.0 - t };
            space.push(curve.evaluate_point(k, span.evaluate(t))?);
        }
        let points = space.iter().map(|&p| self.flat(p)).collect();
        Ok(Some(Side {
            edge: e,
            face,
            space,
            points,
            straight: curve.is_linear(k, self.tol, false)?.linear,
        }))
    }

    /// The face across `side` from the one it is read on.
    fn wall(&self, b: &Brep, side: &Side) -> Result<Option<FaceId>> {
        let faces = edge::faces(b, side.edge, None)?;
        Ok(faces.into_iter().find(|&f| f != side.face))
    }

    /// What the face ends in across `side`, a piece of its end along `dir`: a plane beyond a convex
    /// edge, or a round about a line under the face that is square to the plane at that edge.
    fn beyond(&self, k: &Kernel, b: &mut Brep, side: &Side, dir: Point2) -> Result<Option<Beyond>> {
        let Some(top) = self.wall(b, side)? else {
            return Ok(None);
        };
        if let Some(normal) = plane_normal(k, b, top, self.tol)? {
            if is_concave_edge(k, b, side.edge)? {
                return Ok(None);
            }
            // the face itself lies behind the plane that ends it
            let inward = self.vector(Point2::new(0.0, self.c.other_side));
            let normal = if normal.dot(inward) > 0.0 {
                -normal
            } else {
                normal
            };
            return Ok((normal.dot(inward).abs() > self.tol).then_some(Beyond::Plane(normal)));
        }
        let Some((at, axis, radius)) = cylinder_of(k, b, top)? else {
            return Ok(None);
        };
        let axis = axis.unitize()?;
        // the axis runs along the end, a radius under it: the round turns down from the face
        let from = at - self.point(side.start());
        let aside = from - self.vector(dir) * from.dot(self.vector(dir));
        let under = (aside + self.up * radius).length() <= self.tol;
        let along = axis.cross(self.vector(dir)).length() * self.reach <= self.tol;
        Ok((under && along).then_some(Beyond::Round(at, axis, radius)))
    }

    /// The prism of `region` in the face's own frame, from `depth[0]` to `depth[1]` out of it.
    fn over(&self, region: Region2, depth: [f64; 2]) -> Prism {
        Prism {
            origin: self.c.origin,
            x: self.c.along,
            y: self.c.across,
            region,
            depth,
        }
    }

    /// The end of the face that `first` and `second` are pieces of: both straight, along one line
    /// and the same way, `second` further along it, each a convex edge with one and the same plane
    /// on its other side.
    fn end(&self, k: &Kernel, b: &mut Brep, first: &Side, second: &Side) -> Result<Option<End>> {
        let run = first.end() - first.start();
        let len = length(run);
        if !(first.straight && second.straight && len > self.tol) {
            return Ok(None);
        }
        let dir = run * (1.0 / len);
        let along = |p: Point2| {
            let d = p - first.end();
            (d.x * dir.x + d.y * dir.y, cross(dir, d).abs())
        };
        let (from, to) = (along(second.start()), along(second.end()));
        let in_line = from.1 <= self.tol && to.1 <= self.tol && from.0 > self.tol && to.0 > from.0;
        if !in_line || dir.x.abs() < FACING {
            return Ok(None);
        }
        let (Some(one), Some(other)) = (
            self.beyond(k, b, first, dir)?,
            self.beyond(k, b, second, dir)?,
        ) else {
            return Ok(None);
        };
        let past = match (one, other) {
            (Beyond::Plane(n), Beyond::Plane(m)) if (n - m).length() <= 1e-9 => Past::Plane(n),
            (Beyond::Round(axis, _, r), Beyond::Round(_, _, q)) if (r - q).abs() <= self.tol => {
                Past::Round(axis, r)
            }
            _ => return Ok(None),
        };
        Ok(Some(End {
            at: first.end(),
            dir,
            past,
        }))
    }

    /// The line and the round's face where `side` is a piece of the face's end that runs into a round.
    fn round_beyond(&self, k: &Kernel, b: &mut Brep, side: &Side) -> Result<Option<(End, FaceId)>> {
        let run = side.end() - side.start();
        let len = length(run);
        if !side.straight || len <= self.tol {
            return Ok(None);
        }
        let dir = run * (1.0 / len);
        if dir.x.abs() < FACING {
            return Ok(None);
        }
        let Some(Beyond::Round(axis, _, radius)) = self.beyond(k, b, side, dir)? else {
            return Ok(None);
        };
        let end = End {
            at: side.end(),
            dir,
            past: Past::Round(axis, radius),
        };
        Ok(self.wall(b, side)?.map(|round| (end, round)))
    }

    /// The rim of a hole on the round beyond a face's end: the sides of the round's loop between
    /// `next` and `side`, the two pieces of that end beside the hole. `None` where they don't lie on
    /// one loop of one face.
    fn rim_on_round(
        &self,
        k: &Kernel,
        b: &mut Brep,
        side: &Side,
        next: &Side,
    ) -> Result<Option<Vec<Side>>> {
        let Some(round) = self.wall(b, side)? else {
            return Ok(None);
        };
        if self.wall(b, next)? != Some(round) {
            return Ok(None);
        }
        let loops = face_get_boundary_loops(b, round)?;
        let mut uses = loops.edges.into_iter().zip(loops.orientations);
        for &count in &loops.edge_counts {
            let rim: Vec<(EdgeId, OrientType)> = uses.by_ref().take(count).collect();
            let Some(first) = rim.iter().position(|(e, _)| *e == next.edge) else {
                continue;
            };
            let mut out = Vec::new();
            for &(e, way) in rim.iter().cycle().skip(first + 1).take(count) {
                if e == side.edge {
                    return Ok((!out.is_empty()).then_some(out));
                }
                let Some(on) = self.side(k, b, round, e, way)? else {
                    return Ok(None);
                };
                out.push(on);
            }
        }
        Ok(None)
    }

    /// The plug of `mouth`, which lies across the line `end` between the face and a round of
    /// `radius`, or on the round alone: a strip under both, from half way between the hole and the
    /// edge (or the line) to past the hole's far rim. `None` where it would stand out beside either face, `outline` being the first one's.
    fn plug_round(
        &self,
        k: &Kernel,
        b: &mut Brep,
        mouth: &Mouth,
        end: &End,
        (axis, radius): (Point3, f64),
        outline: &Loop2,
    ) -> Result<Option<Vec<Prism>>> {
        let dir = self.vector(end.dir);
        let at = self.point(end.at);
        // square to the line in the face's plane, away from the edge
        let out = dir.cross(self.up);
        let to_edge = self.vector(Point2::new(0.0, self.c.other_side));
        let (dir, out) = if out.dot(to_edge) > 0.0 {
            (-dir, -out)
        } else {
            (dir, out)
        };
        let steep = -out.dot(to_edge);
        let Some(round) = mouth.sides.last().map(|s| s.face) else {
            return Ok(None);
        };
        let (mut run, mut low) = ([f64::INFINITY, f64::NEG_INFINITY], 0.0_f64);
        let mut turns = [f64::INFINITY, 0.0_f64];
        for p in mouth.sides.iter().flat_map(|s| s.space.iter()) {
            let d = *p - at;
            let (s, u) = (d.dot(out), d.dot(self.up));
            run = [run[0].min(d.dot(dir)), run[1].max(d.dot(dir))];
            low = low.min(s);
            let turn = crate::math::det::atan2(s, u + radius).max(0.0);
            turns = [turns[0].min(turn), turns[1].max(turn)];
        }
        let past = (run[1] - run[0]) * BESIDE;
        let run = [run[0] - past, run[1] + past];
        // from the line on, or from half way between it and the hole
        let from = if low < -self.tol { 0.0 } else { 0.5 * turns[0] };
        let turn = turns[1] + BESIDE * (turns[1] - turns[0]);
        let across = from <= 0.0;
        // half way from the hole to the edge
        let nearest = self.off_edge(end.at) + low * steep;
        let low = low - 0.5 * nearest / steep.max(FACING);
        let thick = (PLUG * self.off_edge(end.at)).min(0.5 * radius);
        let on_round = |turn: f64| {
            let (sin, cos) = (crate::math::det::sin(turn), crate::math::det::cos(turn));
            out * (radius * sin) + self.up * (radius * (cos - 1.0))
        };
        for x in run {
            let foot = self.flat(at + dir * x + out * low);
            if across && outline.holds(foot) != Some(true) {
                return Ok(None);
            }
            for share in [0.5, 1.0] {
                let p = at + dir * x + on_round(from + (turn - from) * share);
                if point_on_face(k, b, round, p, self.tol)?.is_none() {
                    return Ok(None);
                }
            }
        }
        // the round's own axis, so that the strip lies in its very surface
        let center = Point2::new((axis - at).dot(out), (axis - at).dot(self.up));
        let arc = |radius: f64, start: f64, sweep: f64| Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        };
        let quarter = TAU / 4.0;
        let inner = radius - thick;
        let spoke = |r: f64, turn: f64| {
            let (sin, cos) = (crate::math::det::sin(turn), crate::math::det::cos(turn));
            center + Point2::new(r * sin, r * cos)
        };
        let line = |a: Point2, b: Point2| Seg2::Line { a, b };
        let mut segs = vec![
            arc(radius, quarter - from, from - turn),
            line(spoke(radius, turn), spoke(inner, turn)),
            arc(inner, quarter - turn, turn - from),
        ];
        let (rim, under) = (spoke(radius, from), spoke(inner, from));
        if across {
            let (top, foot) = (Point2::new(low, 0.0), Point2::new(low, -thick));
            segs.extend([line(under, foot), line(foot, top), line(top, rim)]);
        } else {
            segs.push(line(under, rim));
        }
        // `out` × `up` is `dir` or against it
        let ahead = out.cross(self.up).dot(dir) > 0.0;
        Ok(Some(vec![Prism {
            origin: at,
            x: out,
            y: self.up,
            region: region(Loop2 { segs })?,
            depth: if ahead { run } else { [-run[1], -run[0]] },
        }]))
    }

    /// The thin solid that closes `mouth` under the face, cut at the plane beyond `end` where the
    /// hole cuts that end. `None` where it would stand out beside the face, whose outer loop is
    /// `outline`.
    fn plug(
        &self,
        mouth: &Mouth,
        end: Option<&End>,
        outline: &Loop2,
    ) -> Result<Option<Vec<Prism>>> {
        let points = || mouth.sides.iter().flat_map(|s| s.points.iter());
        let (mut x, mut off) = ([f64::INFINITY, f64::NEG_INFINITY], [f64::INFINITY, 0.0_f64]);
        for p in points() {
            let u = self.off_edge(*p);
            x = [x[0].min(p.x), x[1].max(p.x)];
            off = [off[0].min(u), off[1].max(u)];
        }
        let past = (x[1] - x[0]) * BESIDE;
        let x = [x[0] - past, x[1] + past];
        // short of the round the face runs into
        let (end, room) = match end {
            Some(End {
                at,
                dir,
                past: Past::Round(..),
            }) => {
                let line = |x: f64| self.off_edge(*at + *dir * ((x - at.x) / dir.x));
                (None, 0.5 * (line(x[0]).min(line(x[1])) - off[1]))
            }
            end => (end, f64::INFINITY),
        };
        // half way down from the hole to the edge, and well past the line the face ends on
        let low = 0.5 * off[0];
        let thick = PLUG * end.map_or(off[1], |end| self.off_edge(end.at).max(off[1]));
        let high = match end {
            Some(_) => 2.0 * off[1] + thick,
            None => off[1] + past.min(room),
        };
        let across = |u: f64| -self.c.other_side * u;
        let foot = [x[0], x[1]].map(|x| Point2::new(x, across(low)));
        if !foot.iter().all(|&p| outline.holds(p) == Some(true)) {
            return Ok(None);
        }
        // beside the hole the plug's sides stand under the face as far as its end
        for x in x {
            let top = match end {
                Some(end) => end.at + end.dir * ((x - end.at.x) / end.dir.x),
                None => Point2::new(x, across(high)),
            };
            let just_in = Point2::new(top.x, top.y + (across(low) - top.y) * 1e-3);
            if outline.holds(just_in) != Some(true) {
                return Ok(None);
            }
        }
        let (a, b) = (across(low), across(high));
        let slab = self.over(rectangle(x, [a.min(b), a.max(b)]), [-thick, 0.0]);
        let mut out = vec![slab];
        if let Some(End {
            at,
            past: Past::Plane(normal),
            ..
        }) = end
        {
            out.push(behind(self.point(*at), *normal, self.reach)?);
        }
        Ok(Some(out))
    }

    /// The hole with `mouth` as what lies on its side of every wall there; `None` where a wall is
    /// neither a plane nor a cylinder, or where the walls have more or less in common than the
    /// mouth holds.
    fn corner_of_walls(&self, k: &Kernel, b: &Brep, mouth: &Mouth) -> Result<Option<Vec<Prism>>> {
        let inside = mouth.inside;
        let rim = || mouth.sides.iter().flat_map(|s| s.space.iter());
        let mut walls: Vec<FaceId> = Vec::new();
        let mut out = Vec::new();
        for side in &mouth.sides {
            let Some(wall) = self.wall(b, side)? else {
                return Ok(None);
            };
            if walls.contains(&wall) {
                continue;
            }
            walls.push(wall);
            let Some(on) = side.middle() else {
                return Ok(None);
            };
            if let Some(normal) = plane_normal(k, b, wall, self.tol)? {
                let from = (inside - on).dot(normal);
                let normal = if from > 0.0 { -normal } else { normal };
                let within = |p: &Point3| (*p - on).dot(normal) <= self.tol;
                if from.abs() <= self.tol || !rim().all(within) {
                    return Ok(None);
                }
                out.push(behind(on, normal, self.reach)?);
                continue;
            }
            let Some((at, axis, radius)) = cylinder_of(k, b, wall)? else {
                return Ok(None);
            };
            let axis = axis.unitize()?;
            let aside = |p: Point3| {
                let d = p - at;
                (d - axis * d.dot(axis)).length()
            };
            let within = |p: &Point3| aside(*p) <= radius + self.tol;
            if aside(inside) >= radius - self.tol || !rim().all(within) {
                return Ok(None);
            }
            let (x, y) = frame_about(axis)?;
            // the point of the axis nearest the mouth, so that the prism reaches past the round
            let origin = at + axis * (inside - at).dot(axis);
            let circle = Seg2::Arc {
                center: Point2::new(0.0, 0.0),
                radius,
                start: 0.0,
                sweep: TAU,
            };
            out.push(Prism {
                origin,
                x,
                y,
                region: Region2 {
                    outer: Loop2 { segs: vec![circle] },
                    holes: Vec::new(),
                },
                depth: [-self.reach, self.reach],
            });
        }
        Ok(Some(out))
    }

    /// The hole with `mouth` as its mouth carried along the face's normal: where every wall runs
    /// square to the face and the mouth is made of lines and circular arcs. One that cuts the
    /// face's end runs on past it between its two outermost sides, two lines that don't close on
    /// each other.
    fn mouth_carried(&self, k: &Kernel, b: &Brep, mouth: &Mouth) -> Result<Option<Vec<Prism>>> {
        /// How far from square a wall may run.
        const SQUARE: f64 = 1e-6;
        let mut segs = Vec::new();
        for side in &mouth.sides {
            let Some(wall) = self.wall(b, side)? else {
                return Ok(None);
            };
            let (a, end) = (side.start(), side.end());
            if let Some(normal) = plane_normal(k, b, wall, self.tol)? {
                // (a wall square to the face is a line over it, whatever its rim on the round is)
                let bent = !side.straight && side.face == self.c.face;
                if normal.dot(self.up).abs() > SQUARE || bent {
                    return Ok(None);
                }
                segs.push(Seg2::Line { a, b: end });
                continue;
            }
            let Some((at, axis, radius)) = cylinder_of(k, b, wall)? else {
                return Ok(None);
            };
            if axis.unitize()?.cross(self.up).length() > SQUARE {
                return Ok(None);
            }
            let center = self.flat(at);
            let mut sweep = 0.0;
            for (p, q) in side.points.iter().zip(side.points.iter().skip(1)) {
                let (p, q) = (*p - center, *q - center);
                sweep += crate::math::det::atan2(cross(p, q), p.x * q.x + p.y * q.y);
            }
            let from = a - center;
            segs.push(Seg2::Arc {
                center,
                radius,
                start: crate::math::det::atan2(from.y, from.x),
                sweep,
            });
        }
        if mouth.open {
            let (Some(Seg2::Line { a, b: down }), Some(Seg2::Line { a: up, b: last })) =
                (segs.first().copied(), segs.last().copied())
            else {
                return Ok(None);
            };
            let (out, back) = (a - down, last - up);
            let (long_out, long_back) = (length(out), length(back));
            if !(long_out > self.tol && long_back > self.tol) {
                return Ok(None);
            }
            let (out, back) = (out * (1.0 / long_out), back * (1.0 / long_back));
            // from the last side's end to the first side's start is across the hole
            let mouth_of = a - last;
            let across = cross(back, mouth_of);
            // the two directions close on each other where one turns towards the other
            if across == 0.0 || cross(back, out) * across.signum() < -SQUARE {
                return Ok(None);
            }
            let (far_out, far_back) = (a + out * self.reach, last + back * self.reach);
            segs.push(Seg2::Line {
                a: last,
                b: far_back,
            });
            segs.push(Seg2::Line {
                a: far_back,
                b: far_out,
            });
            segs.push(Seg2::Line { a: far_out, b: a });
        }
        let region = region(Loop2 { segs })?;
        Ok(Some(vec![self.over(region, [-self.reach, self.reach])]))
    }
}

/// A face's loops, the outer one first, each in its own order. `None` where an edge has no curve.
fn rims_of(
    k: &Kernel,
    b: &mut Brep,
    reading: &Reading<'_>,
    face: FaceId,
) -> Result<Option<Vec<Vec<Side>>>> {
    let loops = face_get_boundary_loops(b, face)?;
    let mut uses = loops.edges.into_iter().zip(loops.orientations);
    let mut rims: Vec<Vec<Side>> = Vec::new();
    for &count in &loops.edge_counts {
        let mut rim = Vec::new();
        for (e, way) in uses.by_ref().take(count) {
            let Some(side) = reading.side(k, b, face, e, way)? else {
                return Ok(None);
            };
            rim.push(side);
        }
        rims.push(rim);
    }
    Ok(Some(rims))
}

/// The holes whose mouths are the loops `inner` of a face, those that lie nearer the edge's line
/// than `contact`. `None` where one is the foot of something that stands on the face.
fn whole_mouths(
    k: &Kernel,
    b: &mut Brep,
    reading: &Reading<'_>,
    inner: &[Vec<Side>],
    contact: f64,
) -> Result<Option<Vec<Mouth>>> {
    let mut out = Vec::new();
    for rim in inner {
        let points = || rim.iter().flat_map(|s| s.points.iter().skip(1));
        if points().all(|&p| reading.off_edge(p) >= contact) {
            continue;
        }
        for side in rim {
            if is_concave_edge(k, b, side.edge)? {
                return Ok(None);
            }
        }
        let from = reading.c.origin;
        let space = rim.iter().flat_map(|s| s.space.iter().skip(1));
        let (sum, count) = space.fold((Vec3::new(0.0, 0.0, 0.0), 0.0), |(sum, count), p| {
            (sum + (*p - from), count + 1.0)
        });
        out.push(Mouth {
            sides: rim.clone(),
            inside: from + sum * (1.0 / count),
            open: false,
            on_round: rim.first().is_some_and(|s| s.face != reading.c.face),
        });
    }
    Ok(Some(out))
}

/// What closes `mouths` and what opens them again. `None` where a plug has no room.
fn closed_and_open(
    k: &Kernel,
    b: &mut Brep,
    reading: &Reading<'_>,
    mouths: &[Mouth],
    end: Option<&End>,
    outline: &Loop2,
) -> Result<Option<BittenEnd>> {
    let mut plugs = Vec::new();
    let mut holes = Some(Vec::new());
    for mouth in mouths {
        let plug = match end {
            Some(
                end @ End {
                    past: Past::Round(axis, radius),
                    ..
                },
            ) if mouth.on_round => {
                reading.plug_round(k, b, mouth, end, (*axis, *radius), outline)?
            }
            _ => reading.plug(mouth, end, outline)?,
        };
        let Some(plug) = plug else {
            return Ok(None);
        };
        plugs.push(plug);
        let hole = match reading.corner_of_walls(k, b, mouth)? {
            None => reading.mouth_carried(k, b, mouth)?,
            hole => hole,
        };
        holes = holes.zip(hole).map(|(mut holes, hole)| {
            holes.push(hole);
            holes
        });
    }
    Ok(Some(BittenEnd { plugs, holes }))
}

/// How far from the edge a round of `radius` touches the face of `c`, a plane beside a plane: its
/// radius times the tangent of half the angle between their normals. `None` beside any other face.
fn contact_of(c: &CarriedFace, radius: f64) -> Option<f64> {
    let [_, cos] = c.other?;
    Some(radius * ((1.0 - cos) / (1.0 + cos).max(f64::MIN_POSITIVE)).sqrt())
}

fn reading_of<'a>(b: &Brep, c: &'a CarriedFace) -> Reading<'a> {
    Reading {
        c,
        up: c.along.cross(c.across),
        tol: (10.0 * b.tolerance()).max(1e-9 * c.reach),
        reach: c.reach,
    }
}

/// The holes in the flat face `c` that a round of `radius` at its edge covers, for the round over a
/// hole that cuts the end of the face beside it ([`bitten_end`]): a drill that opens the wall's top
/// may run on into the floor. `None` where one can't be closed, or where something stands on the
/// face there.
///
/// # Errors
/// Those of the topology queries and the evaluators.
pub fn covered_holes(
    k: &Kernel,
    b: &mut Brep,
    c: &CarriedFace,
    radius: f64,
) -> Result<Option<BittenEnd>> {
    let Some(contact) = contact_of(c, radius) else {
        return Ok(None);
    };
    let reading = reading_of(b, c);
    let Some(rims) = rims_of(k, b, &reading, c.face)? else {
        return Ok(None);
    };
    let Some((outer, inner)) = rims.split_first() else {
        return Ok(None);
    };
    let corners: Vec<Point2> = outer
        .iter()
        .flat_map(|s| s.points.iter().skip(1))
        .copied()
        .collect();
    let outline = polygon(&corners);
    let Some(mouths) = whole_mouths(k, b, &reading, inner, contact)? else {
        return Ok(None);
    };
    closed_and_open(k, b, &reading, &mouths, None, &outline)
}

/// The holes of the flat face `c` beside the straight concave edge `picked` where a hole cuts the
/// straight end of that face, and the face ends there before a round of `radius` touches it
/// ([module documentation](self)). `None` where that is not so: a face that holds the round, one
/// whose end no hole cuts (nor the round it runs into there), one with something standing on it, one
/// whose end is neither one plane nor one such round, or an edge whose other face is not flat.
///
/// # Errors
/// Those of the topology queries and the evaluators.
pub fn bitten_end(
    k: &Kernel,
    b: &mut Brep,
    c: &CarriedFace,
    picked: EdgeId,
    radius: f64,
) -> Result<Option<BittenEnd>> {
    let Some(contact) = contact_of(c, radius) else {
        return Ok(None);
    };
    let reading = reading_of(b, c);
    let Some(rims) = rims_of(k, b, &reading, c.face)? else {
        return Ok(None);
    };
    // the first loop is the face's outer one
    let Some((outer, inner)) = rims.split_first() else {
        return Ok(None);
    };
    let Some(first) = outer.iter().position(|s| s.edge == picked) else {
        return Ok(None);
    };
    let around: Vec<&Side> = outer
        .iter()
        .cycle()
        .skip(first + 1)
        .take(outer.len())
        .collect();
    let corners: Vec<Point2> = around
        .iter()
        .flat_map(|s| s.points.iter().skip(1))
        .copied()
        .collect();
    let outline = polygon(&corners);

    let mut mouths: Vec<Mouth> = Vec::new();
    let mut end: Option<End> = None;
    let mut rounds: Vec<FaceId> = Vec::new();
    let mut at = 0;
    while let Some(side) = around.get(at) {
        at += 1;
        let mut skipped: Vec<&Side> = Vec::new();
        for (step, &next) in around.iter().skip(at).enumerate() {
            let line = if skipped.is_empty() {
                None
            } else {
                reading.end(k, b, side, next)?
            };
            let Some(line) = line else {
                skipped.push(next);
                continue;
            };
            // a hole lies between the line and the edge; what stands past the line is none
            let depth = |p: &Point2| {
                let on = line.at + line.dir * ((p.x - line.at.x) / line.dir.x);
                reading.off_edge(on) - reading.off_edge(*p)
            };
            let bite = skipped.iter().flat_map(|s| s.points.iter());
            let short = reading
                .off_edge(side.end())
                .max(reading.off_edge(next.start()))
                < contact * (1.0 - HOLDS);
            if !short || bite.clone().any(|p| depth(p) < -reading.tol) {
                break;
            }
            let inside = reading.point((side.end() + next.start()) * 0.5);
            let on_round = match line.past {
                Past::Plane(_) => Vec::new(),
                Past::Round(..) => match reading.rim_on_round(k, b, side, next)? {
                    Some(rim) => rim,
                    None => return Ok(None),
                },
            };
            let across = !on_round.is_empty();
            let sides = std::mem::take(&mut skipped).into_iter().cloned();
            mouths.push(Mouth {
                sides: sides.chain(on_round).collect(),
                inside,
                open: !across,
                on_round: across,
            });
            end = Some(line);
            at += step;
            break;
        }
    }
    // holes in the round alone, past the line the face runs into it on
    for side in &around {
        let (Some((line, round)), true) = (
            reading.round_beyond(k, b, side)?,
            reading
                .off_edge(side.start())
                .max(reading.off_edge(side.end()))
                < contact * (1.0 - HOLDS),
        ) else {
            continue;
        };
        if end
            .as_ref()
            .is_some_and(|end| matches!(end.past, Past::Plane(_)))
        {
            return Ok(None);
        }
        end.get_or_insert(line);
        if rounds.contains(&round) {
            continue;
        }
        rounds.push(round);
        let Some(rims) = rims_of(k, b, &reading, round)? else {
            return Ok(None);
        };
        let inner = rims.get(1..).unwrap_or_default();
        let Some(whole) = whole_mouths(k, b, &reading, inner, f64::INFINITY)? else {
            return Ok(None);
        };
        mouths.extend(whole);
    }
    let Some(end) = end.filter(|_| !mouths.is_empty()) else {
        return Ok(None);
    };
    let Some(whole) = whole_mouths(k, b, &reading, inner, f64::INFINITY)? else {
        return Ok(None);
    };
    mouths.extend(whole);
    closed_and_open(k, b, &reading, &mouths, Some(&end), &outline)
}
