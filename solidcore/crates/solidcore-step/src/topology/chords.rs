//! Arcs the file writes as their chords.
//!
//! Some exporters write the circle where a cylinder meets a plane across its axis as the straight
//! `LINE` between the edge's vertices (#14207: 222 edges of a bracket, each up to its cylinder's
//! whole radius off it). The edge then lies farther off the cylinder than an edge's tolerance may
//! cover, so the cylinder's face was left out and the body came in open. The two faces say what
//! the edge is: a line across the axis lies on no cylinder, and the two surfaces meet in one
//! circle. Which of the circle's two arcs between the vertices it is follows from the cylinder
//! face's own orientation, so an arc past a half turn, or a half turn itself, is no guess.
//!
//! Only a shell with such an edge past what a tolerance covers is read this way, with every chord
//! in it, so a file whose chords are covered (a curve drawn in short segments) reads as before.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

use solidcore::math::det;
use solidcore_ops::pcurve::SURFACE_GAP_MARGIN;
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve as BCurve, Frame};

use super::{Builder, Mapped, face_edge_uses, v3};
use crate::assembly::MAX_TOLERANCE;
use crate::geom::Surface;
use crate::p21::{Entity, Param};
use crate::vec::Vec3Geom as _;

/// The arc an edge written as a chord is: from its frame's x axis through `angle` counterclockwise
/// about the cylinder's axis.
#[derive(Clone, Debug)]
pub(super) struct ChordArc {
    frame: Frame,
    radius: f64,
    angle: f64,
    /// It runs from the EDGE_CURVE's start to its end.
    with_step: bool,
}

impl ChordArc {
    pub(super) fn mapped(&self) -> Mapped {
        let curve = BCurve::Circle { frame: self.frame.clone(), radius: self.radius };
        Mapped { curve, interval: [0.0, self.angle], with_step: self.with_step, sense_mismatch: false }
    }

    /// Whether the plane through `origin` with unit normal `normal` holds the arc's circle: every
    /// point of it within `reach`. The farthest is as far as the centre and, on top, the radius
    /// times the normal's part in the circle's plane. The slack is more than the rounding of the
    /// three dot products, each a few units in the last place of its terms.
    fn lies_on(&self, origin: Vec3, normal: Vec3, reach: f64) -> bool {
        let (x, y) = (normal.dot(v3(self.frame.x_axis)), normal.dot(v3(self.frame.y_axis)));
        let d = v3(self.frame.origin) - origin;
        let terms = (d.x * normal.x).abs() + (d.y * normal.y).abs() + (d.z * normal.z).abs();
        let slack = 8.0 * f64::EPSILON * (terms + self.radius);
        d.dot(normal).abs() + self.radius * (x * x + y * y).sqrt() + slack <= reach
    }
}

/// One use of an edge by a loop of a cylinder's face.
struct Side {
    edge: u64,
    /// The loop runs from the EDGE_CURVE's start to its end.
    along: bool,
    line: bool,
    /// Its vertices as the loop runs: their heights along the axis, and their places across it.
    heights: [f64; 2],
    across: [Vec3; 2],
}

impl Side {
    /// The angle about `axis` from its start to its end, counterclockwise, in `[0, 2 pi)`.
    fn turn(&self, axis: Vec3) -> f64 {
        let [a, b] = self.across;
        let t = det::atan2(a.cross(b).dot(axis), a.dot(b));
        if t < 0.0 { t + TAU } else { t }
    }
}

impl Builder<'_, '_> {
    /// The arcs of the edges of `faces` (a shell's) that are written as their chords; empty where
    /// a tolerance covers every chord. Each has two faces in the shell: a cylinder's, and that of
    /// a plane across its axis. An edge whose arc the faces do not settle is left as written.
    ///
    /// Only the cylinders' faces are looked through, once, unless one has such an edge.
    pub(super) fn chord_arcs(&mut self, faces: &[u64]) -> HashMap<u64, ChordArc> {
        let mut arcs = HashMap::new();
        let mut refused = false;
        for &face in faces {
            let Some(chords) = self.cylinder_chords(face) else { continue };
            for (edge, arc, past) in chords {
                refused |= past;
                arcs.insert(edge, arc);
            }
        }
        if !refused {
            return HashMap::new();
        }
        let reach = self.reach();
        // How many times each is used, and whether a plane across the axis is one of the uses.
        let mut uses: HashMap<u64, (usize, bool)> = HashMap::new();
        for &face in faces {
            let Some(e) = self.face_entity(face, 0).ok().and_then(|f| self.ex.get(f)) else { continue };
            for (edge, _) in face_edge_uses(self.ex, e).into_iter().flatten().flatten() {
                let Some(arc) = arcs.get(&edge) else { continue };
                let flat = match self.face_surface(e).as_deref() {
                    Some(Surface::Plane { position }) => arc.lies_on(v3(position.origin), v3(position.axis), reach),
                    _ => false,
                };
                let seen = uses.entry(edge).or_default();
                seen.0 += 1;
                seen.1 |= flat;
            }
        }
        arcs.retain(|edge, _| uses.get(edge) == Some(&(2, true)));
        arcs
    }

    /// How far a vertex may lie off its faces' surfaces, as the file states.
    fn reach(&self) -> f64 {
        self.asm.stated.max(self.asm.tol)
    }

    fn face_surface(&mut self, face: &Entity) -> Option<std::sync::Arc<Surface>> {
        self.reader.surface(face.params().get(2)?.as_ref_id()?).ok()
    }

    /// The chords of face `face`, where it lies on a cylinder: each edge, its arc, and whether it
    /// lies farther off the cylinder than an edge's tolerance may cover. `None` for any other
    /// face, and for one whose loops do not read or are too long to.
    fn cylinder_chords(&mut self, face: u64) -> Option<Vec<(u64, ChordArc, bool)>> {
        let face = self.face_entity(face, 0).ok()?;
        let e = self.ex.get(face)?;
        if self.ex.get(e.params().get(2)?.as_ref_id()?)?.name() != "CYLINDRICAL_SURFACE" {
            return None;
        }
        let surface = self.face_surface(e)?;
        let Surface::Cylinder { position, radius } = surface.as_ref() else { return None };
        let outward = e.params().get(3)?.as_bool()?;
        let (origin, axis, radius, reach) = (v3(position.origin), v3(position.axis), *radius, self.reach());
        let mut loops = Vec::new();
        for uses in face_edge_uses(self.ex, e)? {
            let sides: Option<Vec<Side>> = uses.into_iter().map(|(edge, along)| self.side(edge, along, origin, axis)).collect();
            loops.push(sides?);
        }
        let level = |s: &Side| {
            let [a, b] = s.heights;
            (a - b).abs() <= reach
        };
        let chord = |s: &Side| {
            let [a, b] = s.across;
            s.line && level(s) && a.dist(b) > reach && [a, b].iter().all(|p| (p.len() - radius).abs() <= reach)
        };
        let straight_up = |s: &Side| {
            let [a, b] = s.across;
            s.line && a.dist(b) <= reach
        };
        let heights = || loops.iter().flatten().flat_map(|s| s.heights);
        let (low, high) = heights().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
        let mut out = Vec::new();
        for sides in &loops {
            // The signed turn of each chord, as the loop runs. The face lies to the left of its
            // loops seen from outside, so where it lies to one side of the chord along the axis,
            // that side says which way round the chord's arc runs.
            let turn = |s: &Side| {
                let [h, _] = s.heights;
                let (above, below) = (high > h + reach, low < h - reach);
                let t = s.turn(axis);
                (above != below).then_some(if above == outward { t } else { t - TAU })
            };
            // Where the face lies to both sides (a step in its outline) the arc is the shorter
            // one, if the loop then closes on the cylinder unrolled: the turns of a loop that
            // bounds a patch add up to nothing, and the other arc would leave a whole turn.
            let shorter = |s: &Side| {
                let t = s.turn(axis);
                if t > PI { t - TAU } else { t }
            };
            let total: f64 = sides.iter().filter(|s| chord(s)).map(|s| turn(s).unwrap_or_else(|| shorter(s))).sum();
            let closes = total.abs() < 1.0 && sides.iter().all(|s| chord(s) || straight_up(s));
            for s in sides.iter().filter(|s| chord(s)) {
                let Some(turn) = turn(s).or_else(|| Some(shorter(s)).filter(|t| closes && t.abs() < PI - 1e-6)) else { continue };
                let ([a, b], [h, _]) = (s.across, s.heights);
                let ccw = turn > 0.0;
                let from = if ccw { a } else { b };
                let x = from * (1.0 / from.len());
                let (o, y) = (origin + axis * h, axis.cross(x));
                let frame = Frame { origin: [o.x, o.y, o.z], x_axis: [x.x, x.y, x.z], y_axis: [y.x, y.y, y.z] };
                let gap = radius - (a + b).len() * 0.5;
                let past = SURFACE_GAP_MARGIN * gap > MAX_TOLERANCE;
                out.push((s.edge, ChordArc { frame, radius, angle: turn.abs(), with_step: ccw == s.along }, past));
            }
        }
        Some(out)
    }

    /// Edge `edge` as a loop of a face on the cylinder about `axis` through `origin` uses it.
    fn side(&mut self, edge: u64, along: bool, origin: Vec3, axis: Vec3) -> Option<Side> {
        let p = self.ex.get(edge)?.params();
        let mut ends = [(0.0, Vec3::new(0.0, 0.0, 0.0)); 2];
        for (slot, i) in ends.iter_mut().zip([1, 2]) {
            let point = self.ex.get(p.get(i)?.as_ref_id()?)?.params().get(1)?.as_ref_id()?;
            let q = v3(self.reader.point(point).ok()?) - origin;
            let h = q.dot(axis);
            *slot = (h, q - axis * h);
        }
        let [(h0, a), (h1, b)] = ends;
        let (heights, across) = if along { ([h0, h1], [a, b]) } else { ([h1, h0], [b, a]) };
        Some(Side { edge, along, line: self.is_line(p.get(3)), heights, across })
    }

    /// Whether an EDGE_CURVE's geometry is a LINE, written bare or as a surface curve's 3D curve.
    fn is_line(&self, geometry: Option<&Param>) -> bool {
        let Some(e) = geometry.and_then(Param::as_ref_id).and_then(|id| self.ex.get(id)) else { return false };
        match e.name() {
            "LINE" => true,
            "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" => {
                e.params().get(1).and_then(Param::as_ref_id).and_then(|id| self.ex.get(id)).is_some_and(|c| c.name() == "LINE")
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plane holds an arc only when all of its circle lies within reach: a plane tilted between
    /// the frame's two axes is farther from the circle than along either axis (0.008 in each over
    /// a radius of 10 is 0.0800 along them and 0.1131 between them), and a tilt adds to the
    /// centre's own distance. The same circle within reach by both together is held.
    #[test]
    fn a_plane_holds_an_arc_only_with_its_whole_circle_in_reach() {
        let frame = Frame { origin: [3.0, -2.0, 7.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
        let arc = ChordArc { frame, radius: 10.0, angle: 1.0, with_step: true };
        let centre = Vec3::new(3.0, -2.0, 7.0);
        let up = Vec3::new(0.0, 0.0, 1.0);
        let between = Vec3::new(0.008, 0.008, (1.0f64 - 2.0 * 0.008 * 0.008).sqrt());
        let along = Vec3::new(0.006, 0.0, (1.0f64 - 0.006 * 0.006).sqrt());
        assert!(arc.lies_on(centre, up, 0.1));
        assert!(arc.lies_on(centre, between, 0.1132));
        assert!(!arc.lies_on(centre, between, 0.1), "0.1131 mm off between the axes");
        assert!(arc.lies_on(centre - along * 0.03, along, 0.1));
        assert!(!arc.lies_on(centre - along * 0.06, along, 0.1), "0.06 mm off at the centre and as much again at the rim");
    }
}
