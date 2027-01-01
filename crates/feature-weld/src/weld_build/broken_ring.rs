//! The rounded or chamfered foot edge of a round part: a boss's, a tube's (outside or in its bore), and the
//! quarter turns at a rounded post's corners (B45-4, B45-8). [`super::edge_break`] welds it as the sharp one
//! and fills the notch, which is turned here instead of drawn straight.
//! shortcut: a side that is a cylinder or a cone; a post's corner no larger than its foot's round (a ball
//! there) keeps its notch, until such a post asks for it.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cad_geom::det::DetMath;
use cad_geom::path::rotate_about;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, FaceSurface, face_surface, revolve};

use super::beside::SAME_WAY;
use super::edge_break::{Notch, broken, length};
use super::{TOUCH, arr, cross, dot, on_face, vadd, vscale, vsub, vunit};

/// The circle, or the piece of one, a round part's side and its foot would meet in.
#[derive(Clone)]
pub(super) struct Ring {
    centre: [f64; 3],
    axis: [f64; 3],
    /// From the axis to where it starts.
    out: [f64; 3],
    radius: f64,
    /// How far round it goes from there about `axis` (radians), a whole turn exactly [`TAU`].
    turn: f64,
}

impl Ring {
    pub(super) fn run(&self) -> f64 {
        self.radius * self.turn
    }

    /// The length of the whole circle.
    pub(super) fn round(&self) -> f64 {
        self.radius * TAU
    }

    pub(super) fn closed(&self) -> bool {
        self.turn >= TAU
    }

    /// `v`, a direction where it starts, carried `t` along it.
    pub(super) fn turned(&self, v: [f64; 3], t: f64) -> [f64; 3] {
        arr(rotate_about(Vec3::from(v), Vec3::from([0.0; 3]), Vec3::from(self.axis), t / self.radius))
    }

    /// The point `t` along it.
    pub(super) fn at(&self, t: f64) -> [f64; 3] {
        vadd(self.centre, self.turned(vscale(self.out, self.radius), t))
    }

    /// How far along it `q` lies (a little less than nothing just before its start), and how far off the
    /// circle.
    pub(super) fn place(&self, q: [f64; 3]) -> Option<(f64, f64)> {
        let v = vsub(q, self.centre);
        let high = dot(v, self.axis);
        let across = vsub(v, vscale(self.axis, high));
        vunit(across)?;
        let turn = dot(cross(self.axis, self.out), across).det_atan2(dot(self.out, across)).rem_euclid(TAU);
        let (t, off) = (turn * self.radius, length(across) - self.radius);
        let t = if self.round() - t < t - self.run() { t - self.round() } else { t };
        Some((t, (off * off + high * high).sqrt()))
    }

    /// What lies between the ring, `up` the side and `back` under the foot, from `from` to `to` along it.
    pub(super) fn block(&self, up: [f64; 3], back: [f64; 3], from: f64, to: f64) -> Option<Body> {
        let place = |v: [f64; 3]| Vec2::new(self.radius + dot(v, self.out), dot(v, self.axis));
        let mut section = [place([0.0; 3]), place(up), place(vadd(up, back)), place(back)];
        // counter-clockwise
        let [o, u, _, b] = section;
        if cad_geom::section_path::cross2(o, u, b) < 0.0 {
            section.reverse();
        }
        let frame = Plane { origin: Vec3::from(self.centre), x: Vec3::from(self.turned(self.out, from)), y: Vec3::from(self.axis) };
        let region = Region2 { outer: Loop2::polygon(&section), holes: Vec::new() };
        let turn = ((to - from) / self.radius).min(TAU);
        let inside = vadd(vscale(self.out, self.radius), vscale(vadd(up, back), 0.5));
        let inside = vadd(self.centre, self.turned(inside, (from + to) / 2.0));
        // (which way a revolve turns depends on the side of the axis its section lies on: both tried)
        [turn, -turn].into_iter().find_map(|turn| {
            let mut made = revolve(&frame, std::slice::from_ref(&region), Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), turn).ok()?;
            let block = made.pop().filter(|_| made.is_empty())?;
            block.contains(Vec3::from(inside)).then_some(block)
        })
    }
}

/// An edge that runs round an axis: a circle, or a piece of one.
struct Arc {
    /// How far along the axis, and how far off it.
    high: f64,
    radius: f64,
    start: [f64; 3],
    turn: f64,
    /// The turn of every edge between the same two faces on this circle.
    all: f64,
}

/// The edge read as `points`, where it runs round the line through `o` along `axis`.
fn arc(points: &[Vec3], o: [f64; 3], axis: [f64; 3]) -> Option<Arc> {
    let split = |p: &Vec3| {
        let v = vsub(arr(*p), o);
        let high = dot(v, axis);
        (high, vsub(v, vscale(axis, high)))
    };
    let (high, across) = split(points.first()?);
    let (first, radius) = (vunit(across)?, length(across));
    let side = cross(axis, first);
    let (mut last, mut lo, mut hi) = (0.0_f64, 0.0_f64, 0.0_f64);
    for p in points {
        let (h, r) = split(p);
        if (h - high).abs() > TOUCH || (length(r) - radius).abs() > TOUCH {
            return None;
        }
        let turn = dot(r, side).det_atan2(dot(r, first));
        // (read on from the point before, past half a turn too)
        last = turn + TAU * ((last - turn) / TAU).round();
        (lo, hi) = (lo.min(last), hi.max(last));
    }
    let turn = hi - lo;
    let start = arr(rotate_about(Vec3::from(first), Vec3::from([0.0; 3]), Vec3::from(axis), lo));
    (radius > TOUCH && turn * radius > TOUCH).then_some(Arc { high, radius, start, turn, all: turn })
}

/// The rounded and chamfered foot edges of part `part` that run round an axis and stand over another part's
/// face.
pub(super) fn rings(part: usize, parts: &[(&str, &Body)]) -> Vec<Notch> {
    let body = parts[part].1;
    let edges = body.edge_faces_and_points();
    let mut sides: BTreeMap<usize, Vec<(usize, &[Vec3])>> = BTreeMap::new();
    for (faces, points) in &edges {
        if let [f, g] = faces[..] {
            sides.entry(f as usize).or_default().push((g as usize, points.as_slice()));
            sides.entry(g as usize).or_default().push((f as usize, points.as_slice()));
        }
    }
    let mut out = Vec::new();
    for (face, on) in sides {
        if body.planar_face(face).is_some() {
            continue;
        }
        let (o, axis, flat) = match face_surface(body, face) {
            Some(FaceSurface::Cone { apex, axis, .. }) => (arr(apex), arr(axis.vec()), true),
            Some(FaceSurface::Torus { center, axis, .. }) => (arr(center), arr(axis.vec()), false),
            _ => continue,
        };
        let mut around: Vec<(usize, Arc)> = Vec::new();
        for (other, points) in on {
            let Some(arc) = arc(points, o, axis) else { continue };
            let same = |(on, a): &&mut (usize, Arc)| *on == other && (a.high - arc.high).abs() <= TOUCH && (a.radius - arc.radius).abs() <= TOUCH;
            match around.iter_mut().find(same) {
                // (a circle in pieces; not a whole one: its longest)
                Some((_, a)) => {
                    let all = a.all + arc.turn;
                    if arc.turn > a.turn {
                        *a = arc;
                    }
                    a.all = all;
                }
                None => around.push((other, arc)),
            }
        }
        for (_, a) in &mut around {
            if (TAU - a.all) * a.radius <= TOUCH {
                a.turn = TAU;
            }
        }
        let found = around.iter().find_map(|wall| around.iter().find_map(|foot| ring(parts, part, (face, flat), (o, axis), wall, foot)));
        out.extend(found);
    }
    out
}

/// The notch at face `face`, turned about `axis`, between its edge with `wall` and its edge with `foot`,
/// where it is one ([`Notch::over`]).
fn ring(
    parts: &[(&str, &Body)],
    part: usize,
    (face, flat): (usize, bool),
    (o, axis): ([f64; 3], [f64; 3]),
    (wall, e): &(usize, Arc),
    (foot, g): &(usize, Arc),
) -> Option<Notch> {
    let body = parts[part].1;
    if wall == foot || !matches!(face_surface(body, *wall), Some(FaceSurface::Cylinder { .. } | FaceSurface::Cone { .. })) {
        return None;
    }
    let under = body.face_plane_normal(*foot).ok().flatten()?.value;
    if dot(under, axis).abs() < SAME_WAY {
        return None;
    }
    // both edges where the side's starts
    let [top, low] = [e, g].map(|a| vadd(vadd(o, vscale(axis, a.high)), vscale(e.start, a.radius)));
    let (_, out) = on_face(body, *wall, top, TOUCH)?;
    let (up, back) = broken(out, under, vsub(low, top))?;
    let radius = e.radius - dot(up, e.start);
    if radius <= TOUCH {
        return None;
    }
    let ring = Ring { centre: vadd(o, vscale(axis, g.high)), axis, out: e.start, radius, turn: e.turn };
    let corner = [ring.at(0.0), ring.at(ring.run())];
    Notch { face, flat, wall: *wall, foot: *foot, out, corner, up, back, ring: Some(ring) }.over(parts, part, under)
}
