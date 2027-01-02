//! The geometry of a sketch plane ([`Plane`]): made from directions, and mapping points to and
//! from it; whether two planes are one, and loops carried from one to the other.

use cad_values::curve_query::PlaneSection;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::aabb2::Aabb2;
use crate::rigid::{Rigid2, Rigid3};
use crate::values::Aabb3;
use crate::vec_geom::{Vec2Geom, Vec3Geom, same_way};

/// A straight segment translated in a given direction, with thickness measured
/// perpendicular to the plane swept out by the segment.
#[derive(Clone, Copy)]
pub struct DirectedWall {
    /// The plane of the wall, with the original segment on its x axis.
    pub plane: Plane,
    /// A plane normal to the travel, through the trailing end of the segment.
    /// A travel beyond all supports measured from here clears them at both ends.
    pub start: Plane,
    end: Vec2,
    step: Vec2,
    /// Where a drafted wall has its thickness, if not at its segment.
    thickness_at: Option<Vec3>,
}

impl DirectedWall {
    /// Reject a missing direction or one parallel to the segment. Near parallel
    /// travel cannot be distinguished reliably from a side of the resulting prism.
    pub fn new([a, b]: [Vec3; 2], direction: Vec3, flip: bool) -> Option<Self> {
        let along = direction.normalized()?;
        let along = if flip { -along } else { along };
        let plane = Plane::new(a, b - a, along)?;
        let step = plane.dir_to_local(along);
        if !step.y.is_finite() || step.y <= 1e-7 {
            return None;
        }
        let start = Plane::from_normal(if step.x < 0.0 { b } else { a }, along)?;
        Some(Self {
            plane,
            start,
            end: Vec2::new((b - a).len(), 0.0),
            step,
            thickness_at: None,
        })
    }

    /// The ends of the segment the wall starts from.
    #[must_use]
    pub fn line(&self) -> [Vec3; 2] {
        [Vec2::ZERO, self.end].map(|at| self.plane.to_world(at))
    }

    /// The unit direction of the travel.
    #[must_use]
    pub fn along(&self) -> Vec3 {
        self.start.normal()
    }

    /// This wall with its thickness on the plane through `at` square to the pull of its draft,
    /// not on the one through its segment.
    #[must_use]
    pub fn with_thickness_at(self, at: Vec3) -> Self {
        Self {
            thickness_at: Some(at),
            ..self
        }
    }

    /// The neutral plane and the pull its sides lean about. `None` for a pull without a direction.
    #[must_use]
    pub fn draft_plane(&self, pull: Vec3) -> Option<(Plane, Vec3)> {
        let (neutral, pull) = self.draft_section().draft_plane(&self.plane, Some(pull))?;
        let origin = self.thickness_at.unwrap_or(neutral.origin);
        Some((Plane { origin, ..neutral }, pull))
    }

    /// Draft about the original sketch line, against the specified travel.
    #[must_use]
    pub fn draft_section(&self) -> crate::extrude::WallSection {
        crate::extrude::WallSection::Path {
            ends: (Vec2::ZERO, self.end),
            direction: self.step,
            reverse: true,
        }
    }

    /// The wall's mid-section. Travel is measured along the specified direction,
    /// retaining even its component along the run.
    pub fn region(&self, travel: f64) -> Region2 {
        let offset = self.step * travel;
        Region2 {
            outer: Loop2::polygon(&[Vec2::ZERO, self.end, self.end + offset, offset]),
            holes: Vec::new(),
        }
    }

    /// The planes around the undrafted wall, `thickness` across and run on by `travel` as
    /// [`region`](Self::region) is, each with what it bounds.
    #[must_use]
    pub fn planes(&self, travel: f64, thickness: f64) -> WallPlanes {
        let out =
            |at: Vec2, normal: Vec2| [self.plane.to_world(at), self.plane.dir_to_world(normal)];
        let across = self.plane.normal();
        let side = |sense: f64| {
            let out = across * sense;
            [self.plane.origin + out * (thickness / 2.0), out]
        };
        // Square to the travel in the plane of the wall, out of it at the end of the run.
        let square = Vec2::new(self.step.y, -self.step.x);
        WallPlanes {
            along: self.along(),
            planes: [
                (WallFace::Start, out(Vec2::ZERO, Vec2::new(0.0, -1.0))),
                (WallFace::Far, out(self.step * travel, Vec2::new(0.0, 1.0))),
                (WallFace::Below, side(-1.0)),
                (WallFace::Above, side(1.0)),
                (WallFace::End, out(Vec2::ZERO, square * -1.0)),
                (WallFace::End, out(self.end, square)),
            ],
        }
    }
}

/// What a face of a [`DirectedWall`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallFace {
    /// Through the drawn segment, where the wall starts.
    Start,
    /// Where the travel ends.
    Far,
    /// The long side under the plane of the wall.
    Below,
    /// The long side over the plane of the wall.
    Above,
    /// Through an end of the drawn segment, along the travel.
    End,
}

/// The planes a straight wall lies between ([`DirectedWall::planes`]).
#[derive(Clone, Debug)]
pub struct WallPlanes {
    /// The unit direction of the travel.
    pub along: Vec3,
    /// What each plane bounds, with a point of it and its unit normal out of the wall.
    pub planes: [(WallFace, [Vec3; 2]); 6],
}

/// Whether a unit direction `dir` runs along `plane` (perpendicular to its normal within `tol`).
#[must_use]
pub fn direction_in_plane(plane: &Plane, dir: Vec3, tol: f64) -> bool {
    dir.is_finite() && dir.dot(plane.normal()).abs() <= tol
}

/// The geometry of a sketch plane ([`Plane`]): made from directions, and mapping points to and
/// from it.
// `new` makes a plane, or none from degenerate axes.
#[allow(clippy::new_ret_no_self)]
pub trait PlaneGeom {
    /// Plane through `origin` with the given axes, re-orthonormalised. `None` if degenerate.
    fn new(origin: Vec3, x: Vec3, y: Vec3) -> Option<Plane>;
    /// Plane through `origin` with normal `n` (in-plane axes chosen deterministically).
    fn from_normal(origin: Vec3, n: impl Into<Vec3>) -> Option<Plane>;
    /// The same plane seen from its other side: a half turn about the sketch x axis (y
    /// reversed), or about the y axis (x reversed) when `about_y`. Still right-handed.
    fn flipped(&self, about_y: bool) -> Plane;
    /// The unit normal, `x × y`.
    fn normal(&self) -> Vec3;
    /// The point in space at sketch point `p`.
    fn to_world(&self, p: Vec2) -> Vec3;
    /// The direction in space of sketch direction `d`.
    fn dir_to_world(&self, d: Vec2) -> Vec3;
    /// The sketch point under `p`, projected along the normal.
    fn to_local(&self, p: Vec3) -> Vec2;
    /// The sketch direction of space direction `d`, projected along the normal: its parts along
    /// the plane's two axes ([`dir_to_world`](Self::dir_to_world) the other way).
    fn dir_to_local(&self, d: Vec3) -> Vec2;
    /// Signed distance of `p` above the plane (along the normal).
    fn height(&self, p: Vec3) -> f64;
    /// Whether a planar face point and unit normal agree with this oriented plane.
    /// Alignment must exceed `min_alignment`; absolute height may equal `max_height`.
    fn matches_oriented_face(
        &self,
        point: Vec3,
        normal: Vec3,
        min_alignment: f64,
        max_height: f64,
    ) -> bool;
    /// The plane moved along its normal by `d`.
    fn offset(&self, d: f64) -> Plane;
    /// The plane turned about its normal by `angle` (radians, from its x axis towards its y axis):
    /// the same origin and normal.
    fn turned(&self, angle: f64) -> Plane;
    /// Whether `now`, parallel to this plane, shows it turned round: from behind, or turned about
    /// its normal. Two directions count as one when their cosine is within `near` of 1. A plane
    /// that looks another way shows other things, and one that only moved is as it was: false.
    fn shown_turned_round(&self, now: &Plane, near: f64) -> bool;
    /// Whether `now` shows this plane from the same side, turned about its normal by another angle
    /// than half round: what is upright on the one is neither upright nor upside down on the other.
    /// Directions count as one as in [`PlaneGeom::shown_turned_round`].
    fn shown_turned_part_way(&self, now: &Plane, near: f64) -> bool;
    /// Intersection of the ray `o + t·dir` with the plane (t may be negative).
    fn intersect_ray(&self, o: Vec3, dir: Vec3) -> Option<Vec3>;
    /// Where the whole line through `o` along `d` meets the plane, in its coordinates: the
    /// point where it crosses, or the line itself when it lies in the plane. `None` when it runs
    /// parallel to the plane off it, or `d` is zero.
    ///
    /// The line counts as parallel when the sine of its angle to the plane is below
    /// [`PARALLEL_SINE`], as a plane does in a sketch's section of it. A parallel line lies in the
    /// plane when its point nearest the plane's origin is within `1e-7` of the plane, relative to
    /// that point's distance from the origin (at least 1): the answer does not depend on which
    /// point of the line `o` is.
    fn line_section(&self, o: Vec3, d: Vec3) -> Option<LineSection>;
}

/// Below this sine of the angle between them, a line or a plane counts as parallel to a plane.
pub const PARALLEL_SINE: f64 = 1e-6;

/// Where a line meets a plane ([`PlaneGeom::line_section`]), in the plane's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineSection {
    /// The line crosses the plane at this point.
    Crossing(Vec2),
    /// The line lies in the plane.
    InPlane {
        /// The line's point nearest the plane's origin.
        at: Vec2,
        /// The line's unit direction.
        dir: Vec2,
    },
}

impl PlaneGeom for Plane {
    fn new(origin: Vec3, x: Vec3, y: Vec3) -> Option<Plane> {
        crate::sketch::plane_new(origin, x, y)
    }
    fn from_normal(origin: Vec3, n: impl Into<Vec3>) -> Option<Plane> {
        let n = n.into().normalized()?;
        // Horizontal planes keep world X as sketch x; others use the horizontal direction Z × n.
        let cand = if n.dot(Vec3::Z).abs() > 0.9 {
            Vec3::X
        } else {
            Vec3::Z.cross(n)
        };
        let x = (cand - n * cand.dot(n)).normalized()?;
        Plane::new(origin, x, n.cross(x))
    }
    fn flipped(&self, about_y: bool) -> Plane {
        if about_y {
            Plane {
                x: -self.x,
                ..*self
            }
        } else {
            Plane {
                y: -self.y,
                ..*self
            }
        }
    }
    fn normal(&self) -> Vec3 {
        crate::sketch::plane_normal(self)
    }
    fn to_world(&self, p: Vec2) -> Vec3 {
        crate::sketch::plane_to_world(self, p)
    }
    fn dir_to_world(&self, d: Vec2) -> Vec3 {
        crate::sketch::plane_dir_to_world(self, d)
    }
    fn to_local(&self, p: Vec3) -> Vec2 {
        self.dir_to_local(p - self.origin)
    }
    fn dir_to_local(&self, d: Vec3) -> Vec2 {
        Vec2::new(d.dot(self.x), d.dot(self.y))
    }
    fn height(&self, p: Vec3) -> f64 {
        (p - self.origin).dot(self.normal())
    }
    fn matches_oriented_face(
        &self,
        point: Vec3,
        normal: Vec3,
        min_alignment: f64,
        max_height: f64,
    ) -> bool {
        normal.dot(self.normal()) > min_alignment && self.height(point).abs() <= max_height
    }
    fn offset(&self, d: f64) -> Plane {
        Plane {
            origin: self.origin + self.normal() * d,
            ..*self
        }
    }
    fn turned(&self, angle: f64) -> Plane {
        let (s, c) = crate::det::DetMath::det_sin_cos(angle);
        Plane {
            origin: self.origin,
            x: self.x * c + self.y * s,
            y: self.y * c - self.x * s,
        }
    }
    fn shown_turned_round(&self, now: &Plane, near: f64) -> bool {
        let along = 1.0 - near;
        self.normal().dot(now.normal()).abs() >= along
            && (self.x.dot(now.x) < along || self.y.dot(now.y) < along)
    }
    fn shown_turned_part_way(&self, now: &Plane, near: f64) -> bool {
        self.shown_turned_round(now, near)
            && self.normal().dot(now.normal()) > 0.0
            && self.x.dot(now.x) > near - 1.0
    }
    fn intersect_ray(&self, o: Vec3, dir: Vec3) -> Option<Vec3> {
        let n = self.normal();
        let den = dir.dot(n);
        if den.abs() < 1e-12 {
            return None;
        }
        let t = (self.origin - o).dot(n) / den;
        t.is_finite().then(|| o + dir * t)
    }
    fn line_section(&self, o: Vec3, d: Vec3) -> Option<LineSection> {
        let u = d.normalized()?;
        if u.dot(self.normal()).abs() >= PARALLEL_SINE {
            return self
                .intersect_ray(o, u)
                .map(|p| LineSection::Crossing(self.to_local(p)));
        }
        // The line's point nearest the plane's origin: the same whichever point `o` is.
        let near = o + u * (self.origin - o).dot(u);
        if self.height(near).abs() > near.dist(self.origin).max(1.0) * 1e-7 {
            return None;
        }
        let dir = self.dir_to_local(u).normalized()?;
        Some(LineSection::InPlane {
            at: self.to_local(near),
            dir,
        })
    }
}

/// A run of length `run` along the unit direction `across`, found from `inset`, a point just in from
/// the curve's end `tip`, measured from the end itself; never behind it.
#[must_use]
pub fn run_from_tip(run: f64, tip: Vec2, inset: Vec2, across: Vec2) -> f64 {
    (run + (inset - tip).dot(across)).max(0.0)
}

/// World points comparing a run across a sketch plane at a curve's tip and just in from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeRunProbes {
    /// The end of the curve.
    pub tip: Vec3,
    /// A point a short way along the curve from the tip.
    pub inset: Vec3,
    /// The end of the run from the tip.
    pub tip_end: Vec3,
    /// The end of the same run from the inset point.
    pub inset_end: Vec3,
    /// The first step away from the tip along the run.
    pub first_step: Vec3,
}

impl EdgeRunProbes {
    /// The two parallel runs of length `reach` along the unit direction `across`,
    /// and a first step of length `step` from the tip, all in `plane`.
    #[must_use]
    pub fn new(plane: &Plane, tip: Vec2, inset: Vec2, across: Vec2, reach: f64, step: f64) -> Self {
        Self {
            tip: plane.to_world(tip),
            inset: plane.to_world(inset),
            tip_end: plane.to_world(tip + across * reach),
            inset_end: plane.to_world(inset + across * reach),
            first_step: plane.to_world(tip + across * step),
        }
    }
}

/// A flat face's outline from its exact edges: its outward normal, the points of its outline
/// (corners, middles of straight edges), and its round edges as circles (the centre and a point
/// on the rim). A disc or a ring has no points, only circles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlatOutline {
    /// The face's outward normal.
    pub normal: Vec3,
    /// Its corners and the middles of its straight edges.
    pub points: Vec<Vec3>,
    /// Its round edges: each circle's centre and a point on its rim.
    pub circles: Vec<(Vec3, Vec3)>,
}

impl FlatOutline {
    /// The face's plane, through one of its outline's points or circle centres.
    pub fn plane(&self) -> Option<Plane> {
        Plane::from_normal(self.anchor()?, self.normal)
    }

    /// The box the outline covers in `plane`'s coordinates, seen along its normal: its points, and
    /// each circle as far as its radius reaches along the plane's two axes. Empty with no outline.
    pub fn shadow(&self, plane: &Plane) -> Aabb2 {
        let mut area = Aabb2::EMPTY;
        for p in &self.points {
            area.add(plane.to_local(*p));
        }
        for (centre, rim) in &self.circles {
            let (c, r) = (plane.to_local(*centre), rim.dist(*centre));
            area.add(Vec2::new(c.x - r, c.y - r));
            area.add(Vec2::new(c.x + r, c.y + r));
        }
        area
    }

    /// A point of the outline: its first point, else its first circle's centre.
    pub fn anchor(&self) -> Option<Vec3> {
        self.points
            .first()
            .copied()
            .or_else(|| self.circles.first().map(|c| c.0))
    }

    /// The outline moved by `by`.
    #[must_use]
    pub fn moved(&self, by: Vec3) -> FlatOutline {
        FlatOutline {
            normal: self.normal,
            points: self.points.iter().map(|p| *p + by).collect(),
            circles: self
                .circles
                .iter()
                .map(|(c, rim)| (*c + by, *rim + by))
                .collect(),
        }
    }

    /// The face made ready to be met flush: its plane and the box its outline covers in it.
    /// `None` with no outline or a degenerate normal.
    pub fn flush_target(&self) -> Option<FlushTarget> {
        let plane = self.plane()?;
        let shadow = self.shadow(&plane);
        (!shadow.is_empty()).then_some(FlushTarget { plane, shadow })
    }

    /// The centre of the box the outline covers in its own plane: a rectangle's centre, a disc's
    /// or a ring's centre. `None` with no outline or a degenerate normal.
    pub fn centre(&self) -> Option<Vec3> {
        let plane = self.plane()?;
        let area = self.shadow(&plane);
        (!area.is_empty())
            .then(|| plane.to_world(area.center()))
            .filter(|c| c.is_finite())
    }
}

/// A flat face made ready to be met flush (Assemble mode's face snap), worked out once: its plane
/// and the box its outline covers in it ([`FlatOutline::flush_target`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlushTarget {
    /// The face's plane, its normal the face's outward normal.
    pub plane: Plane,
    /// The box the face's outline covers in that plane.
    pub shadow: Aabb2,
}

/// How the flat face `moving`, moved on by `by`, comes flush on `target`, which it faces: its
/// signed height above the target's plane and the target's unit normal, so the move `-gap` along
/// that normal puts the two in one plane, facing.
///
/// `None` when the normals are not opposite to within `facing` (the largest `1 + cos` of the angle
/// between them still taken as facing), when the two outlines (round edges included) do not
/// overlap seen along the target's normal, or when `moving` is degenerate (no outline, a zero or
/// non-finite normal).
pub fn flush_gap(
    moving: &FlatOutline,
    by: Vec3,
    target: &FlushTarget,
    facing: f64,
) -> Option<(f64, Vec3)> {
    let n = target.plane.normal();
    if moving.normal.normalized()?.dot(n) > -1.0 + facing {
        return None;
    }
    let moved = moving.moved(by);
    if !moved.shadow(&target.plane).meets(&target.shadow) {
        return None;
    }
    let gap = target.plane.height(moved.anchor()?);
    gap.is_finite().then_some((gap, n))
}

/// The gap between a plane that runs on for ever (through `point`, facing the unit `normal`) and
/// a shape given as triangles (a segment is `[a, b, b]`, a point `[p, p, p]`): 0 where one of
/// them reaches both sides of the plane or has a corner on it, else the height of the nearest
/// corner. Pieces on opposite sides that never meet the plane are not a crossing. Returns the
/// distance, the point on the plane and the point on the shape (the two are one where a triangle
/// crosses). `None` for no triangles, a corner that isn't finite, or a point on the plane that
/// isn't (corners near the largest double).
pub fn gap_to_plane(
    point: Vec3,
    normal: Vec3,
    triangles: impl IntoIterator<Item = [Vec3; 3]>,
) -> Option<(f64, Vec3, Vec3)> {
    let mut nearest: Option<(f64, Vec3)> = None;
    let mut crossing: Option<Vec3> = None;
    for [a, b, c] in triangles {
        let [ha, hb, hc] = [a, b, c].map(|v| (v - point).dot(normal));
        for (v, h) in [(a, ha), (b, hb), (c, hc)] {
            if !h.is_finite() {
                return None;
            }
            if nearest.is_none_or(|(best, _)| h.abs() < best.abs()) {
                nearest = Some((h, v));
            }
        }
        let sides = [((a, ha), (b, hb)), ((b, hb), (c, hc)), ((c, hc), (a, ha))];
        for ((p, hp), (q, hq)) in sides {
            if crossing.is_none() && ((hp < 0.0 && hq > 0.0) || (hp > 0.0 && hq < 0.0)) {
                // Heights of opposite signs near the largest double can overflow their
                // difference; halved, it can't.
                let span = hp - hq;
                let t = if span.is_finite() {
                    hp / span
                } else {
                    (hp * 0.5) / (hp * 0.5 - hq * 0.5)
                };
                crossing = Some(p + (q - p) * t);
            }
        }
    }
    let (h, v) = nearest?;
    if let Some(x) = crossing {
        return x.is_finite().then_some((0.0, x, x));
    }
    let on_plane = v - normal * h;
    on_plane.is_finite().then_some((h.abs(), on_plane, v))
}

/// How deep the two faces of a flat slab lie along the normal of `plane`, each plane a point on it
/// and its unit normal: first the slab's own plane, then the face `thickness` on along its normal.
/// `None` where the slab leans from the plane by more than 1e-9 (the sine of the angle).
#[must_use]
pub fn slab_depths(plane: (Vec3, Vec3), slab: (Vec3, Vec3), thickness: f64) -> Option<[f64; 2]> {
    let (at, normal) = plane;
    let (on, along) = slab;
    if normal.cross(along).len() > 1e-9 {
        return None;
    }
    let near = (on - at).dot(normal);
    Some([near, near + thickness * along.dot(normal)])
}

/// Whether a flat shape on its way from the hull of `from` to the hull of `to` may pass through
/// `plane`, or come to lie on it along a line or an area. `false` only where every point of both
/// is on one side, within `tol`, and the points of `to` on the plane are all one place: the
/// hull of the whole way is then on that side too, and the shape touches the plane at a corner
/// at most where it ends. `true` where either is empty or a height is not finite.
#[must_use]
pub fn swept_through(plane: &Plane, from: &[Vec3], to: &[Vec3], tol: f64) -> bool {
    if from.is_empty() || to.is_empty() {
        return true;
    }
    let on_side = |sign: f64| {
        from.iter()
            .chain(to)
            .all(|&p| plane.height(p).is_finite() && plane.height(p) * sign >= -tol)
    };
    if !on_side(1.0) && !on_side(-1.0) {
        return true;
    }
    let mut touching = to.iter().filter(|&&p| plane.height(p).abs() <= tol);
    let Some(&first) = touching.next() else {
        return false;
    };
    touching.any(|&p| (p - first).len() > tol)
}

/// Orient a unit normal towards a unit direction and report whether it was flipped.
/// Within `tol` of perpendicular in dot product, retain the previous orientation.
#[must_use]
pub fn normal_towards(normal: Vec3, dir: Vec3, tol: f64, was_flipped: bool) -> (Vec3, bool) {
    let facing = normal.dot(dir);
    let flip = if facing.abs() <= tol {
        was_flipped
    } else {
        facing < 0.0
    };
    (if flip { -normal } else { normal }, flip)
}

/// Whether two cutting planes, each a point on it and its unit normal, are one cut as stored: the
/// points within 1e-9 of each other, relative to how far from the origin they lie, and the
/// normals within 1e-9. Planes copied from one another, or read back from a saved number, are;
/// the same plane through another of its points is not.
#[must_use]
pub fn same_cut(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    let tol = 1e-9 * (1.0 + a.0.len().max(b.0.len()));
    (a.0 - b.0).len() <= tol && (a.1 - b.1).len() <= 1e-9
}

/// A box square to the world axes as the three slabs that leave it, along X, Y and Z: each a point
/// of its middle plane on that axis, the axis and its thickness. A side shorter than `thinnest`
/// (a flat body's) grows to it about its middle.
#[must_use]
pub fn box_slabs(b: &Aabb3, thinnest: f64) -> [(Vec3, Vec3, f64); 3] {
    let (middle, size) = (b.center(), b.size());
    [
        (Vec3::X, middle.x, size.x),
        (Vec3::Y, middle.y, size.y),
        (Vec3::Z, middle.z, size.z),
    ]
    .map(|(axis, at, thickness)| (axis * at, axis, thickness.max(thinnest)))
}

/// The box three slabs leave ([`box_slabs`] the other way), each a point of its middle plane, its
/// unit normal and its thickness: `None` unless there is one square to each world axis (its normal
/// within 1e-9 of the axis, either way round), all finite. Squaring the faces to their axes
/// must move them by at most 1e-6 mm across the box (the section join tolerance).
#[must_use]
pub fn box_of_slabs(slabs: &[(Vec3, Vec3, f64)]) -> Option<Aabb3> {
    let &[a, b, c] = slabs else { return None };
    let along = |axis: Vec3| {
        let mut on = [a, b, c].into_iter().filter(|(_, n, _)| {
            (n.dot(axis).abs() - 1.0).abs() <= 1e-9 && n.cross(axis).len() <= 1e-9
        });
        let (at, n, thickness) = on.next()?;
        // Intersect both faces with the axis. The given point can be far from that axis.
        let alignment = n.dot(axis);
        let middle = n.dot(at) / alignment;
        let half = thickness / (2.0 * alignment.abs());
        let (lo, hi) = (middle - half, middle + half);
        (on.next().is_none() && lo.is_finite() && hi.is_finite() && half >= 0.0).then_some((
            lo,
            hi,
            n / alignment - axis,
        ))
    };
    let (x0, x1, dx) = along(Vec3::X)?;
    let (y0, y1, dy) = along(Vec3::Y)?;
    let (z0, z1, dz) = along(Vec3::Z)?;
    let bounds = Aabb3 {
        min: Vec3::new(x0, y0, z0),
        max: Vec3::new(x1, y1, z1),
    };
    // Away from the axis each intercept shifts by -d·p. Bound this over all eight corners.
    let reach = bounds.max.max(-bounds.min);
    [dx, dy, dz]
        .into_iter()
        .all(|d| d.max(-d).dot(reach) <= 1e-6)
        .then_some(bounds)
}

/// Whether two planes (point, unit normal) keep the same half-space. Unlike
/// [`same_cut`], the points may differ along the plane. Check both signed
/// distances so the order does not matter. A faraway point on the plane
/// must not increase the allowed distance between parallel planes.
#[must_use]
pub fn same_half_space(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    let delta = a.0 - b.0;
    (a.1 - b.1).len() <= 1e-9 && a.1.dot(delta).abs() <= 1e-9 && b.1.dot(delta).abs() <= 1e-9
}

/// The point of a shape given as points (its corners, or samples along it) farthest from a plane
/// that runs on for ever (through `point`, facing the unit `normal`), on either side. Returns the
/// distance, the point on the plane and the point on the shape. `None` for no points or one that
/// isn't finite, a distance past the largest double, or a point on the plane past it (a finite
/// distance from a point near the largest double can still put its foot there). A point whose
/// coordinates differ from the plane's point by more than the largest double still gives its
/// distance where that is a double ([`height_above`]).
pub fn farthest_from_plane(
    point: Vec3,
    normal: Vec3,
    points: impl IntoIterator<Item = Vec3>,
) -> Option<(f64, Vec3, Vec3)> {
    let mut farthest: Option<(f64, Vec3)> = None;
    for v in points {
        let h = height_above(point, normal, v);
        if !h.is_finite() {
            return None;
        }
        if farthest.is_none_or(|(best, _)| h.abs() > best.abs()) {
            farthest = Some((h, v));
        }
    }
    let (h, v) = farthest?;
    let on_plane = v - normal * h;
    on_plane.is_finite().then_some((h.abs(), on_plane, v))
}

/// The height of `v` above the plane through `point` facing the unit `normal`, `(v - point) .
/// normal`, worked on quarters: each `v / 4 - point / 4` is at most half the largest double `M`
/// for any two finite points (where `v - point` can pass `M`), and with a unit normal
/// (`|n_x| + |n_y| + |n_z| <= sqrt 3`) every partial sum of the products is at most
/// `sqrt 3 / 2 M < M`, so nothing overflows before the last product by 4. Quartering and the
/// product by 4 are exact, so the height is the plain one's bit for bit wherever that is finite
/// and nothing in it is subnormal. Not finite only for a height past `M`, or a point that is not
/// finite.
fn height_above(point: Vec3, normal: Vec3, v: Vec3) -> f64 {
    let quarter = |a: f64, b: f64| a * 0.25 - b * 0.25;
    let h = quarter(v.x, point.x) * normal.x
        + quarter(v.y, point.y) * normal.y
        + quarter(v.z, point.z) * normal.z;
    h * 4.0
}

/// [`farthest_from_plane`] of a surface inside the box `min`..`max` that reaches from level `low`
/// to level `high` along `normal`, searched on the surface itself (`closest`, as in
/// [`lowest_point`]). `None` where the search finds no point at the farther level.
pub fn farthest_from_plane_in_box(
    point: Vec3,
    normal: Vec3,
    bounds: (Vec3, Vec3),
    (low, high): (f64, f64),
    closest: impl Fn(Vec3) -> Option<Vec3>,
) -> Option<(f64, Vec3, Vec3)> {
    let far = if high.abs() >= low.abs() { high } else { low };
    // The farthest point is the one nearest a plane through that level, facing back.
    let toward = if far < 0.0 { normal } else { -normal };
    let x = lowest_point_in_box(point + normal * far, toward, bounds, 0.0, closest)?;
    farthest_from_plane(point, normal, [x])
}

/// Whether the entire straight segment lies in the plane within `tol`.
#[must_use]
pub fn segment_on_plane(plane: &Plane, segment: [Vec3; 2], tol: f64) -> bool {
    segment.into_iter().all(|p| plane.height(p).abs() <= tol)
}

/// Where a planar rim meets the x axis of a section normal to the sheet.
/// Include *both* ends of a coincident edge. Duplicate hits at vertices are
/// harmless since we classify open intervals, never count crossings.
fn rim_hits(
    section: &Plane,
    lines: &[[Vec3; 2]],
    curves: &impl Fn(&Plane) -> Option<Vec<PlaneSection>>,
    tol: f64,
) -> Option<Vec<f64>> {
    let mut hits = Vec::new();
    for &[a, b] in lines {
        let (p, q) = (section.height(a), section.height(b));
        if !(p.is_finite() && q.is_finite()) {
            return None;
        }
        if p.abs() <= tol {
            hits.push(section.to_local(a).x);
        }
        if q.abs() <= tol {
            hits.push(section.to_local(b).x);
        }
        if (p < -tol && q > tol) || (q < -tol && p > tol) {
            hits.push(section.to_local(a.lerp(b, p / (p - q))).x);
        }
    }
    for cut in curves(section)? {
        // A rim edge wholly on the section line is straight, covered above.
        if let PlaneSection::Meets { points, in_plane } = cut {
            hits.extend(points.into_iter().map(|p| p.x));
            hits.extend(
                in_plane
                    .into_iter()
                    .flat_map(|part| part.ends)
                    .map(|p| section.to_local(p).x),
            );
        }
    }
    hits.iter().all(|x| x.is_finite()).then_some(hits)
}

/// Gaps on either side of a segment in a planar region. Supply its straight
/// rim edges, its curved edges' plane sections, its extent along the segment
/// from the start, and a trimmed-region test for the interval interiors.
/// `None` means positive-length contact or invalid input. An empty list means
/// an open gap with no lateral measurement (including an isolated touch).
#[must_use]
pub fn gaps_beside_segment(
    plane: &Plane,
    [start, end]: [Vec3; 2],
    lines: &[[Vec3; 2]],
    tol: f64,
    extent: impl FnOnce(Vec3, Vec3) -> Option<[f64; 2]>,
    curves: impl Fn(&Plane) -> Option<Vec<PlaneSection>>,
    covered: impl FnOnce(&[Vec3]) -> Option<bool>,
) -> Option<Vec<(Vec3, f64)>> {
    let length = start.dist(end);
    if !(length.is_finite()
        && length > tol
        && tol >= 0.0
        && segment_on_plane(plane, [start, end], tol))
    {
        return None;
    }
    // Give both the section and the order of the reported sides a stable
    // sense when the same edge is stored with its vertices reversed.
    let delta = end - start;
    let along = Vec3::from(crate::affine::unit_axis_direction(delta.into(), tol)?);
    let start = if delta.dot(along) > 0.0 { start } else { end };
    let normal = plane.normal();
    let [low, high] = extent(start, along)?;
    if !(low.is_finite() && high.is_finite() && low <= high) {
        return None;
    }
    let (lo, hi) = (low.max(0.0), high.min(length));
    if hi - lo <= tol {
        return Some(Vec::new());
    }

    // Between successive rim hits the segment stays inside, outside, or on
    // the boundary. This also handles holes, tangencies and coincident edges.
    let longitudinal = Plane::new(start, along, normal)?;
    let mut cuts = rim_hits(&longitudinal, lines, &curves, tol)?;
    cuts.retain(|&x| lo < x && x < hi);
    cuts.extend([lo, hi]);
    cuts.sort_by(f64::total_cmp);
    let probes: Vec<_> = cuts
        .windows(2)
        .filter_map(|pair| {
            let &[a, b] = pair else { return None };
            (b - a > tol).then(|| start + along * a.midpoint(b))
        })
        .collect();
    if covered(&probes)? {
        return None;
    }

    // Measure square across the shared span. A hit at the origin blocks
    // the section: neither ray may travel through material to a farther rim.
    let centre = start + along * lo.midpoint(hi);
    let transverse = Plane::new(centre, normal.cross(along), normal)?;
    let (mut left, mut right) = (None, None);
    for y in rim_hits(&transverse, lines, &curves, tol)? {
        let gap = y.abs();
        if gap <= tol {
            return Some(Vec::new());
        }
        let side = if y < 0.0 { &mut left } else { &mut right };
        if side.is_none_or(|(_, best)| gap < best) {
            *side = Some((centre + transverse.x * y, gap));
        }
    }
    Some(left.into_iter().chain(right).collect())
}

/// The gap to a plane of a connected shape that reaches from level `low` to level `high` along
/// the plane's normal, and the side it stands on (1 above, -1 below). `(0, 0)` where the reach
/// spans the plane.
pub fn gap_of_levels(low: f64, high: f64) -> (f64, f64) {
    if low > 0.0 {
        (low, 1.0)
    } else if high < 0.0 {
        (-high, -1.0)
    } else {
        (0.0, 0.0)
    }
}

/// The point of a surface nearest a plane, where the surface is known to come down to `level`
/// above it (`normal` faces the surface's side). `closest` gives the surface's nearest point to
/// a point in space: asked from far behind the plane, under the best point so far, it steps down
/// to the surface's lowest point. Starts at `start`, a point of the surface, and returns the
/// lowest point reached.
pub fn lowest_point(
    point: Vec3,
    normal: Vec3,
    start: Vec3,
    level: f64,
    closest: impl Fn(Vec3) -> Option<Vec3>,
) -> Vec3 {
    let height = |v: Vec3| (v - point).dot(normal);
    let mut x = start;
    for _ in 0..32 {
        if height(x) - level <= 1e-9 {
            break;
        }
        match closest(x - normal * (height(x) + BEHIND)) {
            Some(next) if height(next) < height(x) => x = next,
            _ => break,
        }
    }
    x
}

/// Far enough behind a plane (mm) that the step across a surface is small beside the step down.
const BEHIND: f64 = 1e4;

/// Points to search a surface from: the middle and the corners of the box `min`..`max` round it.
fn seeds(min: Vec3, max: Vec3) -> [Vec3; 9] {
    let corner = |x: Vec3, y: Vec3, z: Vec3| Vec3::new(x.x, y.y, z.z);
    [
        (min + max) * 0.5,
        min,
        max,
        corner(max, min, min),
        corner(min, max, min),
        corner(min, min, max),
        corner(max, max, min),
        corner(max, min, max),
        corner(min, max, max),
    ]
}

/// [`lowest_point`] of a surface inside the box `min`..`max`, started from below the box's middle
/// and then its corners until one search comes down to `level`. `None` where none does.
pub fn lowest_point_in_box(
    point: Vec3,
    normal: Vec3,
    (min, max): (Vec3, Vec3),
    level: f64,
    closest: impl Fn(Vec3) -> Option<Vec3>,
) -> Option<Vec3> {
    let height = |v: Vec3| (v - point).dot(normal);
    seeds(min, max).into_iter().find_map(|seed| {
        let start = closest(seed - normal * (height(seed) + BEHIND))?;
        let x = lowest_point(point, normal, start, level, &closest);
        ((height(x) - level).abs() <= 1e-6).then_some(x)
    })
}

/// [`point_on_both`] for a surface inside the box `min`..`max`, started under the box's middle and
/// then its corners until one search meets. `None` where none does.
pub fn point_on_both_in_box(
    point: Vec3,
    normal: Vec3,
    (min, max): (Vec3, Vec3),
    closest: impl Fn(Vec3) -> Option<Vec3>,
) -> Option<Vec3> {
    let height = |v: Vec3| (v - point).dot(normal);
    seeds(min, max)
        .into_iter()
        .find_map(|seed| point_on_both(point, normal, seed - normal * height(seed), &closest))
}

/// A point of a surface that lies on a plane, near `start`: the surface's nearest point
/// (`closest`) and the plane's are taken in turn until they are one. `None` where they don't
/// come together.
pub fn point_on_both(
    point: Vec3,
    normal: Vec3,
    start: Vec3,
    closest: impl Fn(Vec3) -> Option<Vec3>,
) -> Option<Vec3> {
    let height = |v: Vec3| (v - point).dot(normal);
    let mut from = start;
    for _ in 0..32 {
        let on_surface = closest(from)?;
        let h = height(on_surface);
        if h.abs() <= 1e-7 {
            return Some(on_surface);
        }
        from = on_surface - normal * h;
    }
    None
}

/// Whether `b` lies on the plane `a`: `a`'s normal points the same way as the unit `normal`
/// ([`same_way`] within `cos_tol`), and `b_origin` is less than `dist_tol` from `a` along `normal`.
/// `false` for numbers that are not finite.
#[must_use]
pub fn same_plane(a: &Plane, normal: Vec3, b_origin: Vec3, cos_tol: f64, dist_tol: f64) -> bool {
    same_way(a.normal(), normal, cos_tol) && (a.origin - b_origin).dot(normal).abs() < dist_tol
}

/// `loops` in `from`'s coordinates, in `to`'s: the two planes are the same plane, with the same
/// normal, and only their origins and the turn of their axes differ. Points move by that shift and
/// turn, an arc's start turns by the angle from `from`'s x axis to `to`'s. Degenerate planes give
/// loops that are not finite, or turned by no angle; never a panic.
#[must_use]
pub fn remap_loops(loops: &[Loop2], from: &Plane, to: &Plane) -> Vec<Loop2> {
    let delta = from.origin - to.origin;
    let tx = delta.dot(to.x);
    let ty = delta.dot(to.y);
    let c_xx = from.x.dot(to.x);
    let c_xy = from.x.dot(to.y);
    let c_yx = from.y.dot(to.x);
    let c_yy = from.y.dot(to.y);
    let angle = crate::det::atan2(c_xy, c_xx);
    let map = |p: Vec2| Vec2::new(tx + p.x * c_xx + p.y * c_yx, ty + p.x * c_xy + p.y * c_yy);
    loops
        .iter()
        .map(|lp| Loop2 {
            segs: lp
                .segs
                .iter()
                .map(|seg| match *seg {
                    Seg2::Line { a, b } => Seg2::Line {
                        a: map(a),
                        b: map(b),
                    },
                    Seg2::Arc {
                        center,
                        radius,
                        start,
                        sweep,
                    } => Seg2::Arc {
                        center: map(center),
                        radius,
                        start: start + angle,
                        sweep,
                    },
                    Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
                        p0: map(p0),
                        p1: map(p1),
                        p2: map(p2),
                        p3: map(p3),
                    },
                    Seg2::Conic { a, apex, b, w } => Seg2::Conic {
                        a: map(a),
                        apex: map(apex),
                        b: map(b),
                        w,
                    },
                    Seg2::Bezier { n, mut p } => {
                        for q in p.iter_mut().take(usize::from(n) + 1) {
                            *q = map(*q);
                        }
                        Seg2::Bezier { n, p }
                    }
                })
                .collect(),
        })
        .collect()
}

/// How a flat face is carried onto a target plane (Replace Face with a plane target).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FaceOntoPlane {
    /// The target is parallel to the face: move the face this far along its normal.
    Offset(f64),
    /// The target is at an angle: turn the face by `angle` radians about `axis` through
    /// `origin` (right-handed), then move it by `translate`.
    Turn {
        /// A point on the turn's axis: the point of the face that was given.
        origin: Vec3,
        /// The turn's unit axis.
        axis: Vec3,
        /// The turn, in radians, under a quarter turn.
        angle: f64,
        /// The move after the turn, along the face's new normal.
        translate: Vec3,
    },
}

/// The motion that puts the flat face through `at`, with unit normal `normal`, onto `target`.
///
/// A target within 1e-9 of parallel (either way round) gives [`FaceOntoPlane::Offset`], with
/// the arithmetic Replace Face has always used for it. Any other target gives
/// [`FaceOntoPlane::Turn`]: the face turns about `at` by the smaller angle that makes it
/// parallel to the target, so it keeps facing out of its body, then moves along its new normal
/// onto the target. `None` for a zero normal.
pub fn face_onto_plane(at: Vec3, normal: Vec3, target: &Plane) -> Option<FaceOntoPlane> {
    let tn = target.normal();
    if normal.dot(tn).abs() >= 1.0 - 1e-9 {
        return Some(FaceOntoPlane::Offset((target.origin - at).dot(normal)));
    }
    let n = normal.normalized()?;
    let along = n.dot(tn);
    // The target's side that the face already faces: a turn under a quarter turn.
    let to = if along < 0.0 { -tn } else { tn };
    let across = n.cross(to);
    let axis = across.normalized()?;
    let angle = crate::det::atan2(across.length(), n.dot(to));
    Some(FaceOntoPlane::Turn {
        origin: at,
        axis,
        angle,
        translate: to * (target.origin - at).dot(to),
    })
}

/// Where the line through `origin` along the unit `direction` meets a plane,
/// measured along the line. Negative distances are behind the origin.
fn cut_station(plane: &Plane, origin: Vec3, direction: Vec3) -> Option<f64> {
    let point = plane.intersect_ray(origin, direction)?;
    Some(crate::affine::distance_along(
        origin.into(),
        direction.into(),
        point.into(),
    ))
}

/// Two rectangular masks in the local xy plane of a slab from z = 0 to
/// `depth` in `frame`, and the width between the masks. Intersect a footprint
/// with each mask to keep just the columns that lie wholly on that side of
/// `plane`, positive side first. The signed height is affine along a column,
/// so the intercepts on the two skins give the exact limits.
///
/// `extent` supplies the footprint's minimum and maximum along a local unit
/// direction. Returns None for a plane parallel to the slab, missing extents
/// or a cut leaving no full depth on either side.
#[must_use]
pub fn slab_clip_masks(
    frame: &Rigid3,
    depth: f64,
    plane: &Plane,
    extent: impl Fn(Vec2) -> Option<(f64, f64)>,
) -> Option<([Region2; 2], f64)> {
    let local = frame.inverse().vector(plane.normal());
    let u = crate::sketch::line_direction(Vec2::ZERO, Vec2::new(local.x, local.y))?;
    let (left, right) = extent(u)?;
    let (bottom, top) = extent(u.perp())?;
    let direction = frame.vector(u.extend(0.0));
    let intercept = |z| cut_station(plane, frame.point(Vec3::new(0.0, 0.0, z)), direction);
    let (a, b) = (intercept(0.0)?, intercept(depth)?);
    if !(left < a.min(b) && a.max(b) < right) {
        return None;
    }
    // Place the other three sides strictly beyond the footprint's bounds.
    let axes = Rigid2::along_unit(u, Vec2::ZERO);
    let point = |x, y| axes.point(Vec2::new(x, y));
    let strip = |lo, hi| Region2 {
        outer: Loop2::polygon(&[
            point(lo, bottom - 1.0),
            point(hi, bottom - 1.0),
            point(hi, top + 1.0),
            point(lo, top + 1.0),
        ]),
        holes: Vec::new(),
    };
    Some((
        [strip(a.max(b), right + 1.0), strip(left - 1.0, a.min(b))],
        (a - b).abs(),
    ))
}

/// A plane perpendicular to a directed segment cuts it into two lengths.
#[derive(Clone, Copy, Debug)]
pub struct TransverseCut {
    /// Distance from the segment's start to the plane.
    pub before: f64,
    /// Distance from the plane to the segment's end.
    pub after: f64,
    /// Whether the plane's positive side contains the start.
    pub start_positive: bool,
}

impl TransverseCut {
    /// Split an interval measured along the segment, measuring the second
    /// part from the cut. None if the plane does not cross its interior.
    #[must_use]
    pub fn split_span(self, (lo, hi): (f64, f64)) -> Option<[(f64, f64); 2]> {
        (lo < self.before && self.before < hi)
            .then_some([(lo, self.before), (0.0, hi - self.before)])
    }

    /// The cut point in another chart of the same segment, starting at
    /// `origin` along unit `direction`.
    #[must_use]
    pub fn point_on(self, origin: Vec2, direction: Vec2) -> Vec2 {
        Rigid2::along_unit(direction, origin).point(Vec2::new(self.before, 0.0))
    }
}

/// Cut a segment drawn in the local xy plane of `frame`, from `origin` along
/// unit `direction`. None unless `plane` is perpendicular to the segment and
/// crosses its interior. Parallel offsets of the segment have the same cut.
#[must_use]
pub fn transverse_cut(
    frame: &Rigid3,
    origin: Vec2,
    direction: Vec2,
    length: f64,
    plane: &Plane,
) -> Option<TransverseCut> {
    let axis = frame.vector(direction.extend(0.0));
    // For unit directions this distance is the sine of the angular error.
    if crate::vec_geom::line_point_distance(Vec3::ZERO, axis, plane.normal()) > 1e-12 {
        return None;
    }
    let start = frame.point(origin.extend(0.0));
    let before = cut_station(plane, start, axis)?;
    (0.0 < before && before < length).then_some(TransverseCut {
        before,
        after: length - before,
        start_positive: plane.height(start) >= 0.0,
    })
}

#[cfg(test)]
mod plane_cut_tests {
    use super::*;
    use crate::profile::Seg2Geom;

    #[test]
    fn the_two_skin_limits_reverse_with_the_plane() {
        let frame = Rigid3 {
            shift: Vec3::new(25.0, 0.0, 0.0),
            ..Rigid3::IDENTITY
        };
        // A 100 by 40 rectangle centred on the slab origin.
        let extent = |u: Vec2| {
            let reach = 50.0 * u.x.abs() + 20.0 * u.y.abs();
            Some((-reach, reach))
        };
        let bounds = |mask: &Region2| {
            let mut b = Aabb2::EMPTY;
            for s in &mask.outer.segs {
                b.add(s.start());
            }
            assert!(b.min.y < -20.0 && b.max.y > 20.0);
            b
        };
        // x + z = 40 crosses the skins at local x = 15 and x = 12.5.
        let through = Vec3::new(40.0, 0.0, 0.0);
        let tool = Plane::from_normal(through, Vec3::X + Vec3::Z).expect("plane");
        let ([right, left], gap) = slab_clip_masks(&frame, 2.5, &tool, extent).expect("cut");
        assert!((bounds(&right).min.x - 15.0).abs() < 1e-12);
        assert!((bounds(&left).max.x - 12.5).abs() < 1e-12);
        assert!((gap - 2.5).abs() < 1e-12);
        let (reversed, width) =
            slab_clip_masks(&frame, 2.5, &tool.flipped(false), extent).expect("cut");
        let [first, second] = reversed;
        assert_eq!(bounds(&first), bounds(&left));
        assert_eq!(bounds(&second), bounds(&right));
        assert_eq!(width, gap);
    }

    #[test]
    fn a_square_cut_loses_no_width_and_both_sides_need_full_depth() {
        let frame = Rigid3::IDENTITY;
        let extent = |_| Some((0.0, 100.0));
        let at = Vec3::new(5.0, 0.0, 0.0);
        let tool = Plane::from_normal(at, Vec3::X).expect("plane");
        let (_, gap) = slab_clip_masks(&frame, 5.0, &tool, extent).expect("cut");
        assert_eq!(gap, 0.0);
        assert!(slab_clip_masks(&frame, 5.0, &Plane::XY, extent).is_none());
        let slanted = Plane::from_normal(at, Vec3::X + Vec3::Z).expect("plane");
        assert!(slab_clip_masks(&frame, 6.0, &slanted, extent).is_none());
    }

    #[test]
    fn a_transverse_cut_rebases_both_charts_and_trimmed_spans() {
        let frame = Rigid3::frame(Vec3::ZERO, Vec3::Y, -Vec3::X).expect("frame");
        let tool = Plane::from_normal(Vec3::new(0.0, 17.0, 0.0), -Vec3::Y).expect("plane");
        let origin = Vec2::new(5.0, 4.0);
        let cut = transverse_cut(&frame, origin, Vec2::X, 30.0, &tool).expect("cut");
        assert!(cut.start_positive);
        assert_eq!((cut.before, cut.after), (12.0, 18.0));
        assert_eq!(cut.point_on(origin, Vec2::X), Vec2::new(17.0, 4.0));
        assert_eq!(cut.point_on(Vec2::Y, -Vec2::Y), Vec2::new(0.0, -11.0));
        assert_eq!(
            cut.split_span((1.0, 28.0)),
            Some([(1.0, 12.0), (0.0, 16.0)])
        );
        assert!(cut.split_span((12.0, 29.0)).is_none());
        assert!(transverse_cut(&frame, origin, Vec2::X, 12.0, &tool).is_none());
        assert!(transverse_cut(&frame, origin, Vec2::Y, 30.0, &tool).is_none());
    }
}

#[cfg(test)]
mod remap_tests {
    use std::f64::consts::FRAC_PI_2;

    use super::*;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// Between two coplanar planes, the second turned 90°, (1, 0) maps to (0, -1) and an arc's start
    /// turns by the same -90°. The same plane 1 mm off, or facing the other way, is not the same
    /// plane; degenerate planes and empty loops give no panic.
    #[test]
    fn loops_remap_between_coplanar_planes() {
        let from = Plane::XY;
        let to = Plane {
            origin: Vec3::ZERO,
            x: Vec3::new(0.0, 1.0, 0.0),
            y: Vec3::new(-1.0, 0.0, 0.0),
        };
        assert!(same_plane(&from, Vec3::Z, to.origin, 1e-9, 1e-7));
        assert!(!same_plane(
            &from,
            Vec3::Z,
            Vec3::new(0.0, 0.0, 1.0),
            1e-9,
            1e-7
        ));
        assert!(!same_plane(&from, -Vec3::Z, to.origin, 1e-9, 1e-7));
        assert!(!same_plane(
            &from,
            Vec3::new(f64::NAN, 0.0, 0.0),
            to.origin,
            1e-9,
            1e-7
        ));
        let loops = [Loop2 {
            segs: vec![
                Seg2::Line {
                    a: v(1.0, 0.0),
                    b: v(0.0, 0.0),
                },
                Seg2::Arc {
                    center: v(0.0, 0.0),
                    radius: 1.0,
                    start: 0.3,
                    sweep: 1.0,
                },
            ],
        }];
        let out = remap_loops(&loops, &from, &to);
        assert_eq!(
            out[0].segs[0],
            Seg2::Line {
                a: v(0.0, -1.0),
                b: v(0.0, 0.0)
            }
        );
        assert_eq!(
            out[0].segs[1],
            Seg2::Arc {
                center: v(0.0, 0.0),
                radius: 1.0,
                start: 0.3 - FRAC_PI_2,
                sweep: 1.0
            }
        );
        assert!(remap_loops(&[], &from, &to).is_empty());
        let flat = Plane {
            origin: Vec3::ZERO,
            x: Vec3::ZERO,
            y: Vec3::ZERO,
        };
        assert_eq!(remap_loops(&loops, &flat, &to).len(), 1);
    }
}

#[cfg(test)]
mod shown_turned_round_tests {
    use super::*;

    /// Fuzz (#32741): any plane is shown turned round from behind and turned about its normal, and
    /// not as it is, moved, turned by less than counts, tilted, or by a plane that isn't a number.
    #[test]
    fn a_plane_is_shown_turned_round_from_behind_or_turned_about_its_normal() {
        let near = 1e-9;
        let mut rng = crate::test_rng::Rng::new(0x3274_1003);
        for case in 0..4000 {
            let n = Vec3::new(
                rng.range(-1.0, 1.0),
                rng.range(-1.0, 1.0),
                rng.range(-1.0, 1.0),
            );
            let origin = Vec3::new(rng.range(-1e6, 1e6), rng.range(-1e6, 1e6), 3.0);
            let Some(was) = Plane::from_normal(origin, n) else {
                continue;
            };
            let was = was.turned(rng.range(-3.0, 3.0));
            let some = rng.range(1e-3, 3.0);
            for (what, now, want) in [
                ("from behind", was.flipped(false), true),
                ("from behind, the other way", was.flipped(true), true),
                ("upside down", was.turned(std::f64::consts::PI), true),
                ("turned", was.turned(some), true),
                ("as it was", was, false),
                ("moved", was.offset(some), false),
                ("hardly turned", was.turned(1e-6), false),
            ] {
                assert_eq!(was.shown_turned_round(&now, near), want, "{case}: {what}");
            }
            let tilted = Plane {
                y: was.normal(),
                ..was
            };
            assert!(!was.shown_turned_round(&tilted, near), "{case}: tilted");
            let lost = Plane {
                x: Vec3::new(f64::NAN, 0.0, 0.0),
                ..was
            };
            assert!(!was.shown_turned_round(&lost, near), "{case}: no number");
        }
    }

    /// Turned by a quarter either way, or by a hundredth of a degree less than half round, a plane is
    /// turned part way; as it is, half round and from behind it is not.
    #[test]
    fn a_plane_is_turned_part_way_by_any_angle_but_half_round() {
        let was = Plane::from_normal(Vec3::new(4.0, -7.0, 2.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
        let turned = |degrees: f64| was.turned(degrees.to_radians());
        for (what, now, want) in [
            ("as it was", turned(0.0), false),
            ("a quarter", turned(90.0), true),
            ("a quarter the other way", turned(-90.0), true),
            ("nearly half round", turned(179.99), true),
            ("half round", turned(180.0), false),
            ("from behind", was.flipped(false), false),
            ("from behind, the other way", was.flipped(true), false),
            (
                "from behind and a quarter",
                turned(90.0).flipped(true),
                false,
            ),
        ] {
            assert_eq!(was.shown_turned_part_way(&now, 1e-9), want, "{what}");
        }
    }
}

#[cfg(test)]
mod face_onto_plane_tests {
    use super::*;

    /// `p` turned by `angle` about the unit `axis` through `origin` (Rodrigues).
    fn turned(p: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Vec3 {
        let v = p - origin;
        let (s, c) = crate::det::sin_cos(angle);
        origin + v * c + axis.cross(v) * s + axis * (axis.dot(v) * (1.0 - c))
    }

    fn target(origin: Vec3, normal: Vec3) -> Plane {
        Plane::from_normal(origin, normal).expect("plane")
    }

    /// A parallel target, facing either way, is a plain offset along the face's normal.
    #[test]
    fn a_parallel_target_is_an_offset() {
        let at = Vec3::new(5.0, 5.0, 10.0);
        for n in [Vec3::Z, -Vec3::Z] {
            let t = target(Vec3::new(0.0, 0.0, 15.0), n);
            assert_eq!(
                face_onto_plane(at, Vec3::Z, &t),
                Some(FaceOntoPlane::Offset(5.0))
            );
        }
    }

    /// A target at 45°: the face turns a quarter of a half turn, whichever way the target's
    /// normal points, and three points of the face land on the target plane.
    #[test]
    fn a_tilted_target_turns_the_face_onto_it() {
        let at = Vec3::new(5.0, 5.0, 15.0);
        for n in [
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(-1.0, 0.0, 1.0),
        ] {
            let t = target(Vec3::new(0.0, 0.0, 15.0), n);
            let Some(FaceOntoPlane::Turn {
                origin,
                axis,
                angle,
                translate,
            }) = face_onto_plane(at, Vec3::Z, &t)
            else {
                panic!("a turn for {n:?}");
            };
            assert!(
                (angle - std::f64::consts::FRAC_PI_4).abs() < 1e-12,
                "{angle}"
            );
            let moved_normal = turned(Vec3::Z, Vec3::ZERO, axis, angle);
            assert!(
                moved_normal.dot(Vec3::Z) > 0.0,
                "still faces up: {moved_normal:?}"
            );
            for p in [at, Vec3::new(0.0, 0.0, 15.0), Vec3::new(10.0, 10.0, 15.0)] {
                let q = turned(p, origin, axis, angle) + translate;
                assert!(t.height(q).abs() < 1e-9, "{p:?} lands at {q:?}");
            }
        }
    }

    /// A zero normal has no motion.
    #[test]
    fn a_zero_normal_has_no_motion() {
        let t = target(Vec3::ZERO, Vec3::Z);
        assert_eq!(face_onto_plane(Vec3::ZERO, Vec3::ZERO, &t), None);
    }
}

#[cfg(test)]
mod flush_tests {
    use super::*;

    #[test]
    fn oriented_face_matching_preserves_alignment_and_height_boundaries() {
        let plane = Plane {
            origin: Vec3::new(3.0, 5.0, 7.0),
            x: Vec3::X,
            y: Vec3::Y,
        };
        // In-plane displacement is irrelevant; the height bound is inclusive.
        assert!(plane.matches_oriented_face(Vec3::new(100.0, -20.0, 7.25), Vec3::Z, 0.5, 0.25));
        assert!(plane.matches_oriented_face(Vec3::new(100.0, -20.0, 6.75), Vec3::Z, 0.5, 0.25));
        assert!(!plane.matches_oriented_face(Vec3::new(3.0, 5.0, 7.5), Vec3::Z, 0.5, 0.25));
        assert!(!plane.matches_oriented_face(plane.origin, -Vec3::Z, 0.5, 0.25));
        // The alignment bound is strict, even at exact equality.
        assert!(!plane.matches_oriented_face(plane.origin, Vec3::Z, 1.0, 0.25));
        assert!(!plane.matches_oriented_face(plane.origin, Vec3::X, 0.0, 0.25));
    }

    const DOWN: Vec3 = Vec3::new(0.0, 0.0, -1.0);

    /// The square 0..10 × 0..10 at height `z`, by its corners, facing `normal`.
    fn square(z: f64, normal: Vec3) -> FlatOutline {
        let points = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]
            .map(|(x, y)| Vec3::new(x, y, z))
            .to_vec();
        FlatOutline {
            normal,
            points,
            circles: Vec::new(),
        }
    }

    /// A disc of radius `r` about `(x, 0, z)`, facing `normal`: no points, one circle.
    fn disc(x: f64, z: f64, r: f64, normal: Vec3) -> FlatOutline {
        let centre = Vec3::new(x, 0.0, z);
        FlatOutline {
            normal,
            points: Vec::new(),
            circles: vec![(centre, centre + Vec3::new(0.0, r, 0.0))],
        }
    }

    /// A bottom face 1.5 above a top face it overlaps (moved on by 3 sideways): the gap is 1.5
    /// along the top face's normal; below the plane it is negative, and the move goes up.
    #[test]
    fn a_facing_overlapping_face_is_its_height_above_the_plane() {
        let top = square(10.0, Vec3::Z).flush_target().expect("target");
        let gap = flush_gap(&square(11.5, DOWN), Vec3::new(3.0, 0.0, 0.0), &top, 2e-4);
        assert_eq!(gap, Some((1.5, Vec3::Z)));
        assert_eq!(
            flush_gap(&square(9.0, DOWN), Vec3::ZERO, &top, 2e-4).map(|f| f.0),
            Some(-1.0)
        );
    }

    /// Facing the same way, tilted past the tolerance, side by side with no overlap, or with a
    /// zero normal: no snap.
    #[test]
    fn faces_that_do_not_face_or_overlap_do_not_snap() {
        let top = square(10.0, Vec3::Z).flush_target().expect("target");
        assert!(flush_gap(&square(12.0, Vec3::Z), Vec3::ZERO, &top, 2e-4).is_none());
        let tilted = square(12.0, Vec3::new(0.1, 0.0, -1.0));
        assert!(flush_gap(&tilted, Vec3::ZERO, &top, 2e-4).is_none());
        assert!(flush_gap(&square(12.0, DOWN), Vec3::new(20.0, 0.0, 0.0), &top, 2e-4).is_none());
        assert!(flush_gap(&square(12.0, Vec3::ZERO), Vec3::ZERO, &top, 2e-4).is_none());
        assert_eq!(FlatOutline::default().flush_target(), None);
    }

    /// Two discs, off centre from each other: a disc has no outline points, only its rim, so
    /// they meet as long as their rims overlap (6 apart with radii 5 and 4), and not when they
    /// are apart (12 apart).
    #[test]
    fn off_centre_discs_meet_by_their_rims() {
        let base = disc(0.0, 10.0, 5.0, Vec3::Z)
            .flush_target()
            .expect("target");
        assert_eq!(
            flush_gap(&disc(6.0, 10.5, 4.0, DOWN), Vec3::ZERO, &base, 2e-4),
            Some((0.5, Vec3::Z))
        );
        assert!(flush_gap(&disc(12.0, 10.5, 4.0, DOWN), Vec3::ZERO, &base, 2e-4).is_none());
    }
}

#[cfg(test)]
mod outline_tests {
    use super::*;

    /// A rectangle's centre is its middle, a disc's its centre, a ring's (two circles) its centre,
    /// whatever point of the outline the plane goes through.
    #[test]
    fn an_outlines_centre_is_the_middle_of_what_it_covers() {
        let rect = FlatOutline {
            normal: Vec3::Z,
            points: vec![
                Vec3::new(2.0, 1.0, 5.0),
                Vec3::new(12.0, 1.0, 5.0),
                Vec3::new(12.0, 7.0, 5.0),
                Vec3::new(2.0, 7.0, 5.0),
            ],
            circles: Vec::new(),
        };
        assert_eq!(rect.centre(), Some(Vec3::new(7.0, 4.0, 5.0)));
        let ring = FlatOutline {
            normal: Vec3::new(0.0, 0.0, -1.0),
            points: Vec::new(),
            circles: vec![
                (Vec3::new(3.0, 4.0, 2.0), Vec3::new(3.0, 1.0, 2.0)),
                (Vec3::new(3.0, 4.0, 2.0), Vec3::new(8.0, 4.0, 2.0)),
            ],
        };
        assert_eq!(ring.centre(), Some(Vec3::new(3.0, 4.0, 2.0)));
        let shadow = ring.shadow(&ring.plane().expect("plane"));
        assert_eq!(
            shadow.size(),
            Vec2::new(10.0, 10.0),
            "the outer circle's reach"
        );
        assert_eq!(FlatOutline::default().centre(), None);
    }
}

#[cfg(test)]
mod turned_tests {
    use super::*;

    /// On the plane through (1, 2, 3) with x = (0.6, 0.8, 0) and y = Z the normal is
    /// x × y = (0.8, -0.6, 0), so 5 along it is (1 + 4, 2 - 3, 3) = (5, -1, 3). 2 along x and 3
    /// along y from there is (6.2, 0.6, 6), which lies at (2, 3) in the first plane, 5 above it.
    /// Both maps keep to the plain component sums, bit for bit: callers' results rest on them.
    #[test]
    fn an_offset_plane_moves_along_its_normal_and_keeps_its_coordinates() {
        let base = Plane {
            origin: Vec3::new(1.0, 2.0, 3.0),
            x: Vec3::new(0.6, 0.8, 0.0),
            y: Vec3::Z,
        };
        let moved = base.offset(5.0);
        assert!((moved.origin - Vec3::new(5.0, -1.0, 3.0)).len() < 1e-12);
        assert_eq!((moved.x, moved.y), (base.x, base.y));
        let p = Vec3::new(6.2, 0.6, 6.0);
        for plane in [base, moved] {
            let at = plane.to_local(p);
            assert!((at.x - 2.0).abs() < 1e-12 && (at.y - 3.0).abs() < 1e-12);
        }
        assert!((base.height(p) - 5.0).abs() < 1e-12);

        let skew = base.turned(0.3);
        let (o, x, y, n) = (skew.origin, skew.x, skew.y, skew.normal());
        let by = Vec3::new(o.x + n.x * 0.7, o.y + n.y * 0.7, o.z + n.z * 0.7);
        assert_eq!(skew.offset(0.7).origin, by);
        let d = [p.x - o.x, p.y - o.y, p.z - o.z];
        let local = Vec2::new(
            d[0] * x.x + d[1] * x.y + d[2] * x.z,
            d[0] * y.x + d[1] * y.y + d[2] * y.z,
        );
        assert_eq!(skew.to_local(p), local);
    }

    /// `turned(a)` turns the frame about its normal from x towards y:
    /// x' = x·cos a + y·sin a, y' = y·cos a − x·sin a. On XY (x = X, y = Y, normal Z):
    /// a = 90° gives x' = Y, y' = −X; a = 30° gives x' = (√3/2, 1/2, 0), y' = (−1/2, √3/2, 0).
    /// The normal x' × y' = (x × y)(cos² a + sin² a) and the origin stay as they were, so the
    /// turned plane's local (1, 0) is the world point origin + x'.
    #[test]
    fn a_turned_plane_keeps_its_origin_and_normal_and_turns_x_towards_y() {
        let near = |a: Vec3, b: Vec3| {
            (a.x - b.x).abs() < 1e-12 && (a.y - b.y).abs() < 1e-12 && (a.z - b.z).abs() < 1e-12
        };
        let base = Plane {
            origin: Vec3::new(1.0, 2.0, 3.0),
            ..Plane::XY
        };
        let quarter = base.turned(std::f64::consts::FRAC_PI_2);
        assert!(near(quarter.x, Vec3::Y), "{:?}", quarter.x);
        assert!(
            near(quarter.y, Vec3::new(-1.0, 0.0, 0.0)),
            "{:?}",
            quarter.y
        );
        assert!(near(quarter.origin, base.origin) && near(quarter.normal(), Vec3::Z));
        let local = quarter.to_local(Vec3::new(1.0, 3.0, 3.0));
        assert!(
            (local.x - 1.0).abs() < 1e-12 && local.y.abs() < 1e-12,
            "{local:?}"
        );
        let h = 3f64.sqrt() / 2.0;
        let third = base.turned(std::f64::consts::FRAC_PI_6);
        assert!(near(third.x, Vec3::new(h, 0.5, 0.0)), "{:?}", third.x);
        assert!(near(third.y, Vec3::new(-0.5, h, 0.0)), "{:?}", third.y);
        assert!(near(third.normal(), Vec3::Z));
    }
}

#[cfg(test)]
mod gap_to_plane_tests {
    use super::*;

    fn points<const N: usize>(p: [Vec3; N]) -> [[Vec3; 3]; N] {
        p.map(|p| [p, p, p])
    }

    #[test]
    fn the_farthest_point_is_the_highest_off_the_plane_on_either_side() {
        let pts = [
            Vec3::new(30.0, 40.0, 5.0),
            Vec3::new(0.0, 0.0, -8.0),
            Vec3::new(500.0, 0.0, 1.0),
        ];
        let (d, on_plane, on_item) =
            farthest_from_plane(Vec3::ZERO, Vec3::Z, pts).expect("farthest");
        assert_eq!((d, on_item), (8.0, pts[1]));
        assert_eq!(on_plane, Vec3::ZERO);
        assert!(farthest_from_plane(Vec3::ZERO, Vec3::Z, []).is_none());
        assert!(
            farthest_from_plane(Vec3::ZERO, Vec3::Z, [Vec3::new(0.0, 0.0, f64::NAN)]).is_none()
        );
        // coordinates the largest double apart along x, 1 apart along the normal y: 1 off
        let wide = farthest_from_plane(
            Vec3::new(-f64::MAX, 0.0, 0.0),
            Vec3::Y,
            [Vec3::new(f64::MAX, 1.0, 0.0)],
        );
        assert_eq!(wide.map(|(d, _, _)| d), Some(1.0));
        // the largest double apart on every axis, the normal (1, 1, -1.2) made unit: the first
        // two products alone pass the largest double, the third brings the height back under it
        // (2 M (2 - 1.2) / sqrt(3.44) = 0.8627 M). Its point on the plane is past the largest
        // double (z = M + 0.647 * 0.8627 M), so there is no answer (#35917).
        let m = f64::MAX;
        let n = Vec3::new(1.0, 1.0, -1.2).normalized().expect("a direction");
        let d = height_above(Vec3::new(-m, -m, -m), n, Vec3::new(m, m, m));
        assert!((d / m - 1.6 / 3.44f64.sqrt()).abs() < 1e-12, "{}", d / m);
        assert!(farthest_from_plane(Vec3::new(-m, -m, -m), n, [Vec3::new(m, m, m)]).is_none());
        // A finite height from a point near the largest double whose point on the plane is past
        // it (#35917): y is M + 0.447 M * 0.447.
        let tilted = Vec3::new(1.0, -0.5, 0.0).normalized().expect("unit");
        let far = Vec3::new(m, m, 0.0);
        assert!(height_above(Vec3::ZERO, tilted, far).is_finite());
        assert!(farthest_from_plane(Vec3::ZERO, tilted, [far]).is_none());
        assert!(gap_to_plane(Vec3::ZERO, tilted, [[far, far, far]]).is_none());
        // a height past the largest double
        assert!(
            farthest_from_plane(
                Vec3::new(-f64::MAX, 0.0, 0.0),
                Vec3::X,
                [Vec3::new(f64::MAX, 0.0, 0.0)]
            )
            .is_none()
        );
        // A ball of radius 5 about (0, 0, -20), and one farther off than the search's step.
        for (centre, want) in [
            (Vec3::new(0.0, 0.0, -20.0), 25.0),
            (Vec3::new(3.0, 0.0, 2e4), 2e4 + 5.0),
        ] {
            let closest = |p: Vec3| (p - centre).normalized().map(|to| centre + to * 5.0);
            let reach = (centre.z - 5.0, centre.z + 5.0);
            let bounds = (
                centre - Vec3::new(5.0, 5.0, 5.0),
                centre + Vec3::new(5.0, 5.0, 5.0),
            );
            let (d, _, x) = farthest_from_plane_in_box(Vec3::ZERO, Vec3::Z, bounds, reach, closest)
                .expect("ball");
            assert!(
                (d - want).abs() < 1e-6 && (x.dist(centre) - 5.0).abs() < 1e-6,
                "{d} {x:?}"
            );
        }
    }

    /// The XY plane drawn at the origin, and points far from it.
    #[test]
    fn a_plane_runs_on_for_ever_so_its_gap_is_the_height_of_the_nearest_point() {
        let above = [Vec3::new(30.0, 40.0, 5.0), Vec3::new(40.0, 50.0, 15.0)];
        let (d, on_plane, on_item) = gap_to_plane(Vec3::ZERO, Vec3::Z, points(above)).expect("gap");
        assert_eq!(d, 5.0);
        assert_eq!(on_plane, Vec3::new(30.0, 40.0, 0.0));
        assert_eq!(on_item, above[0]);
        let below = [Vec3::new(1.0, 2.0, -7.0), Vec3::new(1.0, 2.0, -3.0)];
        assert_eq!(
            gap_to_plane(Vec3::ZERO, Vec3::Z, points(below)).map(|g| g.0),
            Some(3.0)
        );
        // A plane through (0, 0, 2) facing -Z: the same heights, mirrored.
        let normal = Vec3::new(0.0, 0.0, -1.0);
        assert_eq!(
            gap_to_plane(
                Vec3::new(0.0, 0.0, 2.0),
                normal,
                points([Vec3::new(9.0, 9.0, 5.0)])
            )
            .map(|g| g.0),
            Some(3.0)
        );
    }

    /// A triangle that reaches both sides meets the plane: the gap is 0 and both points are
    /// where its side crosses.
    #[test]
    fn a_triangle_across_the_plane_has_no_gap() {
        let across = [[
            Vec3::new(30.0, 40.0, -5.0),
            Vec3::new(30.0, 40.0, 5.0),
            Vec3::new(36.0, 40.0, 5.0),
        ]];
        let (d, a, b) = gap_to_plane(Vec3::ZERO, Vec3::Z, across).expect("gap");
        assert_eq!(d, 0.0);
        assert_eq!(a, b);
        assert_eq!(a, Vec3::new(30.0, 40.0, 0.0));
        // Heights near the largest double whose difference overflows still cross in the
        // middle, not at a corner.
        let big = Vec3::new(0.45 * f64::MAX, 0.45 * f64::MAX, 0.0);
        let tilted = Vec3::new(1.0, 1.0, 0.0).normalized().expect("unit");
        assert!(!(big.dot(tilted) - (-big).dot(tilted)).is_finite());
        let (d, a, _) = gap_to_plane(Vec3::ZERO, tilted, [[big, -big, -big]]).expect("gap");
        assert_eq!((d, a), (0.0, Vec3::ZERO));
        // A corner on the plane and the rest above it: touching.
        let touching = points([Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 4.0)]);
        assert_eq!(
            gap_to_plane(Vec3::ZERO, Vec3::Z, touching).map(|g| g.0),
            Some(0.0)
        );
    }

    /// Pieces on opposite sides that never meet the plane stand off it by the nearer one.
    #[test]
    fn pieces_on_both_sides_are_not_a_crossing() {
        let apart = points([Vec3::new(1.0, 1.0, -3.0), Vec3::new(1.0, 1.0, 2.0)]);
        let (d, on_plane, on_item) = gap_to_plane(Vec3::ZERO, Vec3::Z, apart).expect("gap");
        assert_eq!(d, 2.0);
        assert_eq!(on_plane, Vec3::new(1.0, 1.0, 0.0));
        assert_eq!(on_item, Vec3::new(1.0, 1.0, 2.0));
    }

    /// No triangles, or a corner that isn't a number, gives no gap.
    #[test]
    fn nothing_to_measure_gives_no_gap() {
        assert!(gap_to_plane(Vec3::ZERO, Vec3::Z, []).is_none());
        let nan = points([Vec3::new(0.0, 0.0, f64::NAN)]);
        assert!(gap_to_plane(Vec3::ZERO, Vec3::Z, nan).is_none());
    }

    #[test]
    fn levels_give_the_gap_and_the_side() {
        assert_eq!(gap_of_levels(2.0, 5.0), (2.0, 1.0));
        assert_eq!(gap_of_levels(-5.0, -2.0), (2.0, -1.0));
        assert_eq!(gap_of_levels(-1.0, 1.0), (0.0, 0.0));
    }

    /// A ball of radius 5 centred at (7, 0, `z`).
    fn ball(z: f64) -> impl Fn(Vec3) -> Option<Vec3> {
        let centre = Vec3::new(7.0, 0.0, z);
        move |p| Some(centre + (p - centre) * (5.0 / p.dist(centre)))
    }

    #[test]
    fn the_nearest_point_of_a_ball_is_found_from_any_point_of_it() {
        let start = Vec3::new(12.0, 0.0, 20.0);
        let x = lowest_point(Vec3::ZERO, Vec3::Z, start, 15.0, ball(20.0));
        assert!(x.dist(Vec3::new(7.0, 0.0, 15.0)) < 1e-3, "{x:?}");
        assert!((x.z - 15.0).abs() <= 1e-8, "{x:?}");
    }

    #[test]
    fn a_point_on_both_a_ball_and_a_plane() {
        let x = point_on_both(Vec3::ZERO, Vec3::Z, Vec3::new(12.0, 1.0, 0.0), ball(3.0))
            .expect("they meet");
        assert!(x.z.abs() <= 1e-7, "{x:?}");
        assert!(
            (x.dist(Vec3::new(7.0, 0.0, 3.0)) - 5.0).abs() <= 1e-7,
            "{x:?}"
        );
        assert!(point_on_both(Vec3::ZERO, Vec3::Z, Vec3::ZERO, ball(30.0)).is_none());
    }

    #[test]
    fn a_surface_is_searched_from_its_box() {
        let around = |z: f64| (Vec3::new(2.0, -5.0, z - 5.0), Vec3::new(12.0, 5.0, z + 5.0));
        let x = lowest_point_in_box(Vec3::ZERO, Vec3::Z, around(20.0), 15.0, ball(20.0));
        assert!(
            x.is_some_and(|x| x.dist(Vec3::new(7.0, 0.0, 15.0)) < 1e-3),
            "{x:?}"
        );
        // A level the surface never comes down to.
        assert!(lowest_point_in_box(Vec3::ZERO, Vec3::Z, around(20.0), 1.0, ball(20.0)).is_none());
        let x = point_on_both_in_box(Vec3::ZERO, Vec3::Z, around(3.0), ball(3.0));
        assert!(x.is_some_and(|x| x.z.abs() <= 1e-7), "{x:?}");
    }
}

#[cfg(test)]
mod dir_to_local_tests {
    use super::*;

    #[test]
    fn edge_run_probes_follow_the_plane_axes_and_origin() {
        let plane = Plane {
            origin: Vec3::new(10.0, 20.0, 30.0),
            ..Plane::YZ
        };
        let p = EdgeRunProbes::new(&plane, Vec2::ZERO, Vec2::X, Vec2::Y, 2.0, 0.25);
        assert_eq!(p.tip, plane.origin);
        assert_eq!(p.inset, Vec3::new(10.0, 21.0, 30.0));
        assert_eq!(p.tip_end, Vec3::new(10.0, 20.0, 32.0));
        assert_eq!(p.inset_end, Vec3::new(10.0, 21.0, 32.0));
        assert_eq!(p.first_step, Vec3::new(10.0, 20.0, 30.25));
    }

    /// A direction's sketch parts don't depend on where the plane is: on a level plane far from the
    /// origin they are its x and y; on a tilted plane they undo `dir_to_world`, match the
    /// difference of two points' `to_local`, and drop the part along the normal.
    #[test]
    fn a_directions_sketch_parts_are_its_parts_along_the_axes() {
        let level = Plane::from_normal(Vec3::new(5.0, 6.0, 7.0), Vec3::Z).expect("plane");
        assert_eq!(
            level.dir_to_local(Vec3::new(3.0, 4.0, 9.0)),
            Vec2::new(3.0, 4.0)
        );
        let tilted = Plane::new(Vec3::new(-2.0, 1.0, 4.0), Vec3::X, Vec3::new(0.0, 1.0, 1.0))
            .expect("plane");
        let near = |a: Vec2, b: Vec2| (a.x - b.x).abs() <= 1e-12 && (a.y - b.y).abs() <= 1e-12;
        let v = Vec2::new(7.5, -3.25);
        assert!(near(tilted.dir_to_local(tilted.dir_to_world(v)), v));
        let (a, b) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(-4.0, 8.0, 0.5));
        assert!(near(
            tilted.dir_to_local(b - a),
            tilted.to_local(b) - tilted.to_local(a)
        ));
        assert!(near(
            tilted.dir_to_local(tilted.normal() * 9.0),
            Vec2::new(0.0, 0.0)
        ));
    }
}

#[cfg(test)]
mod same_cut_tests {
    use super::*;

    /// A 20 x 10 x 10 box is three slabs and back; two slabs, a leaning one and two along one axis
    /// are no box.
    #[test]
    fn a_box_is_three_slabs_square_to_the_axes() {
        let b = Aabb3 {
            min: Vec3::new(20.0, 15.0, 10.0),
            max: Vec3::new(40.0, 25.0, 20.0),
        };
        let slabs = box_slabs(&b, 0.01);
        assert_eq!(slabs[0], (Vec3::new(30.0, 0.0, 0.0), Vec3::X, 20.0));
        assert_eq!(slabs[1], (Vec3::new(0.0, 20.0, 0.0), Vec3::Y, 10.0));
        assert_eq!(slabs[2], (Vec3::new(0.0, 0.0, 15.0), Vec3::Z, 10.0));
        // in any order, turned over, and through any other point of the middle plane
        let [x, y, z] = slabs;
        assert_eq!(
            box_of_slabs(&[z, (y.0 + Vec3::new(3.0, 0.0, 9.0), -y.1, y.2), x]),
            Some(b)
        );
        assert_eq!(box_of_slabs(&[x, y]), None);
        assert_eq!(box_of_slabs(&[x, y, (z.0, y.1, z.2)]), None);
        assert_eq!(
            box_of_slabs(&[x, y, (z.0, Vec3::new(0.0, 0.6, 0.8), z.2)]),
            None
        );
        assert_eq!(box_of_slabs(&[x, y, (z.0, z.1, f64::NAN)]), None);
        // a flat side is `thinnest` thick, about where it lies
        let flat = Aabb3 {
            max: Vec3::new(40.0, 25.0, 10.0),
            ..b
        };
        assert_eq!(
            box_slabs(&flat, 0.01)[2],
            (Vec3::new(0.0, 0.0, 10.0), Vec3::Z, 0.01)
        );
    }

    #[test]
    fn almost_axial_slabs_keep_their_intercepts_only_when_the_faces_stay_close() {
        let y = (Vec3::ZERO, Vec3::Y, 10.0);
        let z = (Vec3::ZERO, Vec3::Z, 10.0);
        // x + 1e-10 y = 0.01, whichever way the normal faces.
        let n = Vec3::new(1.0, 1e-10, 0.0);
        for normal in [n, -n] {
            let x = (Vec3::new(0.0, 1e8, 0.0), normal, 10.0);
            let b = box_of_slabs(&[x, y, z]).unwrap();
            assert!((b.min.x + 4.99).abs() < 1e-12);
            assert!((b.max.x - 5.01).abs() < 1e-12);
            // At y = 1e8, snapping to the intercept would move the face by 0.01 mm.
            assert!(box_of_slabs(&[x, (y.0, y.1, 2e8), z]).is_none());
        }
    }

    #[test]
    fn a_half_space_allows_a_different_point_on_the_plane_only() {
        let a = (Vec3::new(0.0, 15.0, 0.0), Vec3::Y);
        let b = (Vec3::new(1e8, 15.0, 2.0), Vec3::Y);
        assert!(same_half_space(a, b) && same_half_space(b, a));
        assert!(!same_half_space(a, (b.0, -b.1)));
        assert!(!same_half_space(a, (Vec3::new(1e8, 15.001, 2.0), b.1)));
        let n = Vec3::new(0.6, 0.8, 0.0);
        assert!(same_half_space(
            (Vec3::ZERO, n),
            (Vec3::new(4.0, -3.0, 7.0), n)
        ));
    }

    /// A cut is the same as itself read back with a rounding, and not the same moved by a
    /// micrometre, turned over, or through another point of the same plane.
    #[test]
    fn a_cut_is_the_same_to_a_rounding_only() {
        let cut = (Vec3::new(20.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        assert!(same_cut(cut, (Vec3::new(20.0 + 1e-12, 0.0, 0.0), cut.1)));
        assert!(!same_cut(cut, (Vec3::new(20.001, 0.0, 0.0), cut.1)));
        assert!(!same_cut(cut, (cut.0, Vec3::new(-1.0, 0.0, 0.0))));
        assert!(!same_cut(cut, (Vec3::new(20.0, 5.0, 0.0), cut.1)));
    }
}

/// Whether two unit normals point in the same direction within a cosine deficit.
pub fn normals_aligned(a: Vec3, b: Vec3, cosine_deficit: f64) -> bool {
    a.dot(b) >= 1.0 - cosine_deficit
}

#[cfg(test)]
mod normal_alignment_tests {
    use super::*;

    #[test]
    fn mesh_facet_normal_alignment_respects_direction() {
        assert!(normals_aligned(Vec3::Z, Vec3::Z, 1e-6));
        assert!(!normals_aligned(Vec3::Z, -Vec3::Z, 1e-6));
        assert!(!normals_aligned(Vec3::Z, Vec3::X, 1e-6));
    }
}

#[cfg(test)]
mod gap_tests {
    use super::*;
    use crate::ring::Ring;
    use crate::stepped_lines::span_on_line;

    const TOL: f64 = 1e-7;

    fn gaps(segment: [[f64; 2]; 2], loops: &[Ring<[f64; 2]>]) -> Option<Vec<(Vec3, f64)>> {
        let world = |[x, y]: [f64; 2]| Vec3::new(x, y, 0.0);
        let lines: Vec<_> = loops
            .iter()
            .flat_map(Ring::edges)
            .map(|(&a, &b)| [world(a), world(b)])
            .collect();
        let vertices: Vec<_> = lines.iter().map(|[a, _]| (*a).into()).collect();
        gaps_beside_segment(
            &Plane::XY,
            segment.map(world),
            &lines,
            TOL,
            |at, along| span_on_line(&vertices, at.into(), along.into()),
            |_| Some(Vec::new()),
            |points| {
                Some(points.iter().any(|&p| {
                    lines.iter().any(|&[a, b]| p.dist_to_segment(a, b) <= TOL)
                        || loops
                            .iter()
                            .filter(|ring| ring.contains([p.x, p.y]))
                            .count()
                            % 2
                            == 1
                }))
            },
        )
    }

    #[test]
    fn a_tip_at_the_middle_blocks_the_back_edge() {
        let triangle = Ring::from([[0., 7.], [30., 12.5], [0., 18.]]);
        for segment in [[[30., 7.], [30., 18.]], [[30., 18.], [30., 7.]]] {
            assert_eq!(gaps(segment, std::slice::from_ref(&triangle)), Some(vec![]));
        }
    }

    #[test]
    fn both_ends_of_a_step_count_in_either_direction() {
        let plate = Ring::from([
            [0., 7.],
            [25., 7.],
            [25., 12.5],
            [20., 12.5],
            [20., 18.],
            [35., 18.],
            [35., 7.],
            [60., 7.],
            [60., 24.],
            [0., 24.],
        ]);
        for bottom in [7., -10.] {
            for segment in [[[30., bottom], [30., 18.]], [[30., 18.], [30., bottom]]] {
                let sides = gaps(segment, std::slice::from_ref(&plate)).unwrap();
                assert_eq!(
                    sides,
                    [
                        (Vec3::new(35., 12.5, 0.), 5.),
                        (Vec3::new(25., 12.5, 0.), 5.)
                    ]
                );
            }
        }
    }

    #[test]
    fn a_diagonal_inside_a_hole_sees_only_the_hole_walls() {
        let rings = [
            Ring::from([[-8., -8.], [8., -8.], [8., 8.], [-8., 8.]]),
            Ring::from([[0., -4.], [4., 0.], [0., 4.], [-4., 0.]]),
        ];
        let sides = gaps([[-1., -1.], [1., 1.]], &rings).unwrap();
        assert_eq!(sides.len(), 2);
        for (point, gap) in sides {
            assert!((gap - 8.0_f64.sqrt()).abs() < TOL);
            assert!((point.x + point.y).abs() < TOL && (point.x.abs() - 2.).abs() < TOL);
        }
        // Even a short stretch of material beyond the hole supports the end.
        assert_eq!(gaps([[-1., -1.], [2.1, 2.1]], &rings), None);
    }

    #[test]
    fn a_collinear_overlap_supports_the_segment_but_a_shared_end_does_not() {
        let square = [Ring::from([[0., 0.], [4., 0.], [4., 4.], [0., 4.]])];
        assert_eq!(gaps([[4., -8.], [4., 1.]], &square), None);
        assert_eq!(gaps([[4., -8.], [4., 0.]], &square), Some(vec![]));
        assert_eq!(gaps([[2., -8.], [2., 0.]], &square), Some(vec![]));
    }

    #[test]
    fn nonfinite_or_degenerate_sections_are_not_gaps() {
        let square = [Ring::from([[0., 0.], [4., 0.], [4., 4.], [0., 4.]])];
        for x in [1., f64::NAN, f64::INFINITY] {
            assert_eq!(gaps([[1., 5.], [x, 5.]], &square), None);
        }
        let bad = Ring::from([[0., 0.], [f64::NAN, 1.], [2., 0.]]);
        assert_eq!(gaps([[0., 2.], [2., 2.]], &[bad]), None);
        assert_eq!(gaps([[0., 2.], [2., 2.]], &[]), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plane z = 0 (XY): a line at a slant through (5, 0, 10) along (1, 0, 1) crosses it at
    /// x = -5; a line along x through (0, 3, 0) lies in it, and gives the same line from any of
    /// its points; the same line 10 above never meets it; a zero direction gives nothing. A line
    /// tilted by a sine of 1e-9 (noise from a pick) still lies in the plane, from whichever of
    /// its points it is given, and a tilt of 1e-3 crosses it.
    #[test]
    fn a_line_crosses_a_plane_lies_in_it_or_misses_it() {
        let xy = Plane {
            origin: Vec3::ZERO,
            x: Vec3::X,
            y: Vec3::Y,
        };
        let v = Vec3::new;
        let Some(LineSection::Crossing(at)) = xy.line_section(v(5.0, 0.0, 10.0), v(1.0, 0.0, 1.0))
        else {
            panic!("a slanted line crosses the plane");
        };
        assert!((at.x + 5.0).abs() < 1e-12 && at.y.abs() < 1e-12, "{at:?}");
        let along = Some(LineSection::InPlane {
            at: Vec2::new(0.0, 3.0),
            dir: Vec2::new(1.0, 0.0),
        });
        assert_eq!(xy.line_section(v(0.0, 3.0, 0.0), v(2.0, 0.0, 0.0)), along);
        assert_eq!(xy.line_section(v(-40.0, 3.0, 0.0), v(2.0, 0.0, 0.0)), along);
        assert_eq!(xy.line_section(v(0.0, 3.0, 10.0), Vec3::X), None);
        assert_eq!(xy.line_section(v(1.0, 2.0, 3.0), Vec3::ZERO), None);
        // One line, given by three of its points: the answer is the same from each.
        for (tilt, lies) in [(1e-9, true), (1e-3, false)] {
            let u = v(1.0, 0.0, tilt);
            for t in [0.0, 1e3, -1e5] {
                let got = xy.line_section(v(0.0, 3.0, 0.0) + u * t, u);
                let ok = if lies {
                    matches!(got, Some(LineSection::InPlane { .. }))
                } else {
                    matches!(got, Some(LineSection::Crossing(_)))
                };
                assert!(ok, "tilt {tilt}, from t = {t}: {got:?}");
            }
        }
    }

    #[test]
    fn normal_towards_keeps_either_side_at_the_grazing_limit() {
        let n = Vec3::new(0.0, 0.8, 0.6);
        assert_eq!(normal_towards(n, Vec3::Z, 0.6, true), (-n, true));
        assert_eq!(normal_towards(n, -Vec3::Z, 0.6, false), (n, false));
        assert_eq!(normal_towards(n, Vec3::Y, 0.6, true), (n, false));
        assert_eq!(normal_towards(n, -Vec3::Y, 0.6, false), (-n, true));
    }

    #[test]
    fn slab_depths_of_a_slab_on_a_plane_turned_and_leaning() {
        let floor = (Vec3::new(5.0, -3.0, 2.0), Vec3::Z);
        // 2 mm above the plane, 1.5 mm on along its normal, wherever the points lie
        let on = Vec3::new(40.0, 7.0, 4.0);
        assert_eq!(slab_depths(floor, (on, Vec3::Z), 1.5), Some([2.0, 3.5]));
        // turned over, its thickness runs back towards the plane
        assert_eq!(slab_depths(floor, (on, -Vec3::Z), 1.5), Some([2.0, 0.5]));
        assert_eq!(slab_depths(floor, (on, Vec3::X), 1.5), None);
    }

    /// The planes of a wall run obliquely from its segment pass through the corners of its region:
    /// the start through the two at the segment, the far one through the two 10 along the travel,
    /// each end through one of either, and every corner lies halfway between the long sides.
    #[test]
    fn the_planes_of_a_directed_wall_bound_its_region() {
        let segment = [Vec3::new(5.0, 7.0, 3.0), Vec3::new(25.0, 7.0, 3.0)];
        let wall = DirectedWall::new(segment, Vec3::new(3.0, 4.0, 0.0), false).unwrap();
        let on = wall.planes(10.0, 2.0);
        assert!((on.along - Vec3::new(0.6, 0.8, 0.0)).len() < 1e-12);
        let corners = [(5.0, 7.0), (25.0, 7.0), (31.0, 15.0), (11.0, 15.0)];
        let above = |face: WallFace| -> Vec<Vec<i64>> {
            on.planes
                .iter()
                .filter(|(f, _)| *f == face)
                .map(|(_, [at, out])| {
                    corners
                        .iter()
                        .map(|&(x, y)| {
                            let depth = (*at - Vec3::new(x, y, 3.0)).dot(*out);
                            (depth * 1e6).round() as i64
                        })
                        .collect()
                })
                .collect()
        };
        assert_eq!(above(WallFace::Start), [[0, 0, 8_000_000, 8_000_000]]);
        assert_eq!(above(WallFace::Far), [[8_000_000, 8_000_000, 0, 0]]);
        assert_eq!(above(WallFace::Below), [[1_000_000; 4]]);
        assert_eq!(above(WallFace::Above), [[1_000_000; 4]]);
        // The ends are 20 * 0.8 = 16 apart, square to the travel.
        assert_eq!(
            above(WallFace::End),
            [
                [0, 16_000_000, 16_000_000, 0],
                [16_000_000, 0, 0, 16_000_000]
            ]
        );
    }
}

#[cfg(test)]
mod swept_through_tests {
    use super::*;

    /// The plane x = 0, and a strip 2 wide that leans 45 degrees between two such planes, moved
    /// down its normal: its top corner slides up the plane from z 2 to z 3 and no more of it comes
    /// there. Reaching over the plane, ending on it along an edge, or with nothing to tell from,
    /// it may pass.
    #[test]
    fn a_corner_that_slides_along_a_plane_does_not_pass_it() {
        let plane = Plane {
            origin: Vec3::ZERO,
            x: Vec3::Y,
            y: Vec3::Z,
        };
        let v = Vec3::new;
        let from = [
            v(0.0, 0.0, 2.0),
            v(9.0, 0.0, 2.0),
            v(7.0, 2.0, 0.0),
            v(2.0, 2.0, 0.0),
        ];
        let to = [
            v(0.0, 0.0, 3.0),
            v(9.0, 0.0, 3.0),
            v(6.0, 3.0, 0.0),
            v(3.0, 3.0, 0.0),
        ];
        let tol = 1e-6;
        assert!(!swept_through(&plane, &from, &to, tol));
        assert!(!swept_through(&plane.flipped(false), &from, &to, tol));
        // the corner counted once for each edge that ends there
        let twice: Vec<Vec3> = to.iter().chain(&to).copied().collect();
        assert!(!swept_through(&plane, &from, &twice, tol));
        // clear of the plane
        assert!(!swept_through(&plane.offset(-1.0), &from, &to, tol));
        // the plane x = 1 cuts it
        assert!(swept_through(&plane.offset(1.0), &from, &to, tol));
        // an edge of it, or all of it, ends on the plane
        let edge = [v(0.0, 0.0, 3.0), v(0.0, 3.0, 0.0), v(6.0, 3.0, 0.0)];
        assert!(swept_through(&plane, &from, &edge, tol));
        assert!(swept_through(
            &plane,
            &from,
            &[v(0.0, 1.0, 1.0), v(0.0, 2.0, 1.0), v(0.0, 1.0, 5.0)],
            tol
        ));
        assert!(swept_through(&plane, &[], &to, tol) && swept_through(&plane, &from, &[], tol));
        assert!(swept_through(&plane, &from, &[v(f64::NAN, 0.0, 0.0)], tol));
    }

    #[test]
    fn direction_in_plane_checks_orthogonality_and_finiteness() {
        let p = Plane::XY;
        assert!(direction_in_plane(&p, Vec3::X, 1e-6));
        assert!(direction_in_plane(&p, Vec3::Y, 1e-6));
        assert!(!direction_in_plane(&p, Vec3::Z, 1e-6));
        assert!(!direction_in_plane(&p, Vec3::new(1.0, 0.0, 1e-4), 1e-6));
        assert!(!direction_in_plane(&p, Vec3::new(f64::NAN, 0.0, 0.0), 1e-6));
    }
}
