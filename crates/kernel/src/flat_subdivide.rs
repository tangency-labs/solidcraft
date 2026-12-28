//! A display mesh with points added inside its flat faces, for sampling an analysis
//! ([`crate::query::Query::subdivide_flat_edges`]). The mesher gives a flat face only the points
//! of its boundary, so a wall's thickness there would be read at its rim alone.
//!
//! scx's mesher can hold a mesh to an edge length, but that is a new mesh: it refines the curved
//! faces too, has no limit on its points, and does not start with the points of the mesh the
//! caller draws. So the mesh given is split here, and scx says where: a side is split only where
//! its middle lies on the face's exact surface.

use solidcraft_geom::Mesh;
use solidcraft_geom::prelude::*;
use solidcraft_values::Vec3;
use std::collections::{BTreeMap, BTreeSet};

/// How often every side that is too long is halved.
const PASSES: usize = 5;
/// The length (mm) below which a side, or the room round a new point, is none.
const LEAST: f64 = 1e-12;

/// What the split asks of a face's exact surface.
pub(crate) trait Faces {
    /// Whether face `f` lies on a plane.
    fn flat(&self, f: u32) -> bool;
    /// Whether the straight line from `a` to `b`, two points of face `f`, runs on its surface: any
    /// line on a plane, a ruling of a cylinder or a cone.
    fn straight(&self, f: u32, a: Vec3, b: Vec3) -> bool;
}

/// A side of face `.0`'s triangles, between points `.1` < `.2`.
type Side = (u32, u32, u32);

/// The triangles on a side: how many, and the first two.
struct Beside {
    count: usize,
    first: usize,
    second: Option<usize>,
}

struct Split<'a, F> {
    faces: &'a F,
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    /// Each triangle's three points.
    corners: Vec<[u32; 3]>,
    tri_face: Vec<u32>,
}

fn side(f: u32, a: u32, b: u32) -> Side {
    (f, a.min(b), a.max(b))
}

/// `source` with each side of a flat face longer than `max_edge` halved, and each ruling of a
/// cylinder or a cone, up to [`PASSES`] times; then a point inside every such face that has none.
/// The points of `source` come first, in their order, and no more than `max_verts` are made in
/// all; a place is kept for every face that needs its one point, so that large faces do not take
/// them all. Both triangles on a side of one face share its new point. `None` where nothing is
/// split.
pub(crate) fn subdivide(source: &Mesh, faces: &impl Faces, max_edge: f64, max_verts: usize) -> Option<Mesh> {
    if source.positions.len() >= max_verts || !(max_edge.is_finite() && max_edge > 0.0) {
        return None;
    }
    let mut split = Split {
        faces,
        positions: source.positions.clone(),
        normals: source.normals.clone(),
        corners: source.triangle_indices().to_vec(),
        tri_face: source.tri_face.clone(),
    };
    let (sides, bare) = split.without_inside();
    let kept = bare.into_iter().filter(|&f| split.takes_a_point(f, &sides)).count();
    let most = max_verts.saturating_sub(kept);
    let mut changed = false;
    for _ in 0..PASSES {
        if !split.halve(max_edge, most) {
            break;
        }
        changed = true;
    }
    changed |= split.fill_insides(max_verts);
    let Split { positions, normals, corners: triangles, tri_face, .. } = split;
    changed.then(|| Mesh { positions, normals, triangles, tri_face, ..source.clone() })
}

impl<F: Faces> Split<'_, F> {
    fn at(&self, i: u32) -> Option<Vec3> {
        self.positions.get(i as usize).copied()
    }

    /// Adds the point `p`, facing as point `like` does: every point of a flat face faces one way,
    /// and so do the points of one ruling.
    fn push(&mut self, p: Vec3, like: u32) -> Option<u32> {
        let normal = self.normals.get(like as usize).copied()?;
        let i = u32::try_from(self.positions.len()).ok()?;
        self.positions.push(p);
        self.normals.push(normal);
        Some(i)
    }

    /// Halves every side longer than `max_edge` that runs on its face, while there are fewer than
    /// `most` points. Whether any was.
    fn halve(&mut self, max_edge: f64, most: usize) -> bool {
        let mut middles: BTreeMap<Side, Option<u32>> = BTreeMap::new();
        let (triangles, tri_face) = (std::mem::take(&mut self.corners), std::mem::take(&mut self.tri_face));
        let mut any = false;
        for (&[a, b, c], &f) in triangles.iter().zip(&tri_face) {
            let [ab, bc, ca] =
                [(a, b), (b, c), (c, a)].map(|(p, q)| *middles.entry(side(f, p, q)).or_insert_with(|| self.middle(f, p, q, max_edge, most)));
            let pieces: &[[u32; 3]] = match (ab, bc, ca) {
                (Some(ab), Some(bc), Some(ca)) => &[[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]],
                (Some(ab), Some(bc), None) => &[[a, ab, c], [ab, b, bc], [ab, bc, c]],
                (Some(ab), None, Some(ca)) => &[[a, ab, ca], [ab, b, c], [ab, c, ca]],
                (None, Some(bc), Some(ca)) => &[[a, b, bc], [a, bc, ca], [ca, bc, c]],
                (Some(ab), None, None) => &[[a, ab, c], [ab, b, c]],
                (None, Some(bc), None) => &[[a, b, bc], [a, bc, c]],
                (None, None, Some(ca)) => &[[a, b, ca], [ca, b, c]],
                (None, None, None) => &[[a, b, c]],
            };
            any |= pieces.len() > 1;
            self.corners.extend_from_slice(pieces);
            self.tri_face.extend(pieces.iter().map(|_| f));
        }
        any
    }

    /// The new point halfway from `a` to `b` on face `f`, where [`Split::halve`] makes one.
    fn middle(&mut self, f: u32, a: u32, b: u32, max_edge: f64, most: usize) -> Option<u32> {
        let (p, q) = (self.at(a)?, self.at(b)?);
        if self.positions.len() >= most || !(p.dist(q) > max_edge) || !self.faces.straight(f, p, q) {
            return None;
        }
        self.push(p.lerp(q, 0.5), a)
    }

    /// The triangles on every side, and the faces with no point inside: each corner of their
    /// triangles is on a side that only one of them has.
    fn without_inside(&self) -> (BTreeMap<Side, Beside>, BTreeSet<u32>) {
        let mut sides: BTreeMap<Side, Beside> = BTreeMap::new();
        for (t, (&[a, b, c], &f)) in self.corners.iter().zip(&self.tri_face).enumerate() {
            for (p, q) in [(a, b), (b, c), (c, a)] {
                sides
                    .entry(side(f, p, q))
                    .and_modify(|s| {
                        s.count += 1;
                        s.second.get_or_insert(t);
                    })
                    .or_insert(Beside { count: 1, first: t, second: None });
            }
        }
        let rim: BTreeSet<(u32, u32)> = sides.iter().filter(|(_, s)| s.count == 1).flat_map(|(&(f, a, b), _)| [(f, a), (f, b)]).collect();
        let mut bare: BTreeSet<u32> = self.tri_face.iter().copied().collect();
        for (corners, &f) in self.corners.iter().zip(&self.tri_face) {
            if corners.iter().any(|&v| !rim.contains(&(f, v))) {
                bare.remove(&f);
            }
        }
        (sides, bare)
    }

    /// Whether [`Split::fill_insides`] can put a point inside face `f`.
    fn takes_a_point(&self, f: u32, sides: &BTreeMap<Side, Beside>) -> bool {
        self.faces.flat(f)
            || sides
                .range((f, 0, 0)..=(f, u32::MAX, u32::MAX))
                .any(|(&(_, a, b), s)| s.count == 2 && self.at(a).zip(self.at(b)).is_some_and(|(p, q)| self.faces.straight(f, p, q)))
    }

    /// Puts one point inside each face that has none, while there are fewer than `most`: the
    /// middle of a side between two of its triangles or, on a flat face, the centre of the circle
    /// in one of them, whichever has the most room round it. Whether any was put.
    fn fill_insides(&mut self, most: usize) -> bool {
        let (sides, bare) = self.without_inside();
        let mut of_face: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for (t, f) in self.tri_face.iter().enumerate().filter(|(_, f)| bare.contains(*f)) {
            of_face.entry(*f).or_default().push(t);
        }
        let mut pieces: BTreeMap<usize, Vec<[u32; 3]>> = BTreeMap::new();
        for (f, triangles) in of_face {
            if self.positions.len() >= most {
                break;
            }
            let by_side = self.roomiest_side(f, &sides);
            let by_centre = if self.faces.flat(f) { self.roomiest_centre(&triangles) } else { None };
            match (by_side, by_centre) {
                (Some((room, (_, a, b), on)), centre) if centre.is_none_or(|(r, ..)| room >= r) => {
                    let Some(m) = self.at(a).zip(self.at(b)).and_then(|(p, q)| self.push(p.lerp(q, 0.5), a)) else { continue };
                    for t in on {
                        // The corners in order, the new point between the side's two.
                        let Some(&[x, y, z]) = self.corners.get(t) else { continue };
                        let turned = [[x, y, z], [y, z, x], [z, x, y]].into_iter().find(|[p, q, _]| side(f, *p, *q) == side(f, a, b));
                        if let Some([p, q, r]) = turned {
                            pieces.insert(t, vec![[p, m, r], [m, q, r]]);
                        }
                    }
                }
                (_, Some((_, t, centre))) => {
                    let Some(&[a, b, c]) = self.corners.get(t) else { continue };
                    let Some(m) = self.push(centre, a) else { continue };
                    pieces.insert(t, vec![[a, b, m], [b, c, m], [c, a, m]]);
                }
                _ => {}
            }
        }
        if pieces.is_empty() {
            return false;
        }
        let (triangles, tri_face) = (std::mem::take(&mut self.corners), std::mem::take(&mut self.tri_face));
        for (t, (corners, f)) in triangles.into_iter().zip(tri_face).enumerate() {
            let made = pieces.remove(&t).unwrap_or_else(|| vec![corners]);
            self.tri_face.extend(made.iter().map(|_| f));
            self.corners.extend(made);
        }
        true
    }

    /// The side between two triangles of face `f` whose middle has the most room round it: that
    /// room, the side and its two triangles. The room is the distance to the other sides of the
    /// two on a flat face, half the ruling's length on a cylinder or a cone.
    fn roomiest_side(&self, f: u32, sides: &BTreeMap<Side, Beside>) -> Option<(f64, Side, [usize; 2])> {
        let flat = self.faces.flat(f);
        let room = |a: u32, b: u32, on: [usize; 2]| {
            let (p, q) = (self.at(a)?, self.at(b)?);
            if !self.faces.straight(f, p, q) {
                return None;
            }
            let mut room = 0.5 * p.dist(q);
            if flat {
                let middle = p.lerp(q, 0.5);
                for t in on {
                    let other = self.corners.get(t)?.iter().copied().find(|v| *v != a && *v != b)?;
                    let r = self.at(other)?;
                    room = room.min(middle.dist_to_segment(p, r)).min(middle.dist_to_segment(r, q));
                }
            }
            (room > LEAST).then_some(room)
        };
        let mut best: Option<(f64, Side, [usize; 2])> = None;
        for (&at, s) in sides.range((f, 0, 0)..=(f, u32::MAX, u32::MAX)) {
            let (2, Some(second)) = (s.count, s.second) else { continue };
            let on = [s.first, second];
            if let Some(room) = room(at.1, at.2, on).filter(|r| best.is_none_or(|(b, ..)| *r > b)) {
                best = Some((room, at, on));
            }
        }
        best
    }

    /// The one of `triangles` that holds the largest circle: its radius, the triangle and the
    /// circle's centre.
    fn roomiest_centre(&self, triangles: &[usize]) -> Option<(f64, usize, Vec3)> {
        let mut best: Option<(f64, usize, Vec3)> = None;
        for &t in triangles {
            let Some(&[a, b, c]) = self.corners.get(t) else { continue };
            let (Some(a), Some(b), Some(c)) = (self.at(a), self.at(b), self.at(c)) else { continue };
            // The centre weighs each corner by the length of the side across from it.
            let [la, lb, lc] = [b.dist(c), c.dist(a), a.dist(b)];
            let round = la + lb + lc;
            if !(round.is_finite() && round > LEAST) {
                continue;
            }
            let centre = (a * la + b * lb + c * lc) / round;
            let radius = centre.dist_to_segment(a, b).min(centre.dist_to_segment(b, c)).min(centre.dist_to_segment(c, a));
            if radius > LEAST && best.is_none_or(|(r, ..)| radius > r) {
                best = Some((radius, t, centre));
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every face flat.
    struct Flat;

    impl Faces for Flat {
        fn flat(&self, _: u32) -> bool {
            true
        }
        fn straight(&self, _: u32, _: Vec3, _: Vec3) -> bool {
            true
        }
    }

    fn square(at: f64, side: f64) -> [Vec3; 4] {
        [[0.0, 0.0], [side, 0.0], [side, side], [0.0, side]].map(|[x, y]| Vec3::new(at + x, y, 0.0))
    }

    /// The area of `mesh`'s triangles on face `f`, each counted by its turn about z.
    fn area(mesh: &Mesh, f: u32) -> f64 {
        let on = mesh.triangle_indices().iter().zip(&mesh.tri_face).filter(|(_, g)| **g == f);
        on.map(|(t, _)| {
            let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
            let turn = 0.5 * ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x));
            assert!(turn > 0.0, "a triangle is turned over or has no area: {t:?}");
            turn
        })
        .sum()
    }

    /// A 100 mm square beside one of 2 mm, whose sides are all shorter than the 3 mm asked for, and
    /// room for four points more: the large one does not take them all. The points given come first,
    /// and the triangles still cover both squares once.
    #[test]
    fn a_small_face_gets_its_point_beside_a_large_one() {
        let positions = [square(0.0, 100.0), square(200.0, 2.0)].concat();
        let source = Mesh {
            normals: vec![Vec3::new(0.0, 0.0, 1.0); positions.len()],
            positions,
            triangles: vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
            tri_face: vec![0, 0, 1, 1],
            ..Default::default()
        };
        let out = subdivide(&source, &Flat, 3.0, 12).unwrap();
        assert!(out.positions.len() <= 12 && out.normals.len() == out.positions.len());
        assert_eq!(out.positions[..8], source.positions[..]);
        let inside = |x0: f64, side: f64| out.positions.iter().any(|p| p.x > x0 && p.x < x0 + side && p.y > 0.0 && p.y < side);
        assert!(inside(0.0, 100.0) && inside(200.0, 2.0), "{:?}", out.positions);
        assert!((area(&out, 0) - 1e4).abs() < 1e-6 && (area(&out, 1) - 4.0).abs() < 1e-9);
        // No room for a point more.
        assert!(subdivide(&source, &Flat, 3.0, 8).is_none());
    }

    /// A pin of radius 5 and height 40: its wall is split along its rulings, never across, so every
    /// new point stands on the pin (radius 5 on the wall, height 0 or 40 on the ends).
    #[test]
    fn a_cylinders_wall_is_split_along_its_rulings_only() {
        let pin = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 40.0).unwrap();
        let source = pin.mesh(&crate::MeshTolerance::chord(0.05)).unwrap();
        let out = crate::query::Query::of(&pin).subdivide_flat_edges(&source, 3.0, source.positions.len() + 1200).unwrap();
        let first = source.positions.len();
        assert_eq!(out.positions[..first], source.positions[..]);
        let mut on_wall = 0;
        for p in &out.positions[first..] {
            let r = p.dist(Vec3::new(0.0, 0.0, p.z));
            let on_end = p.z.abs() < 1e-9 || (p.z - 40.0).abs() < 1e-9;
            assert!((r - 5.0).abs() < 1e-9 || (on_end && r < 5.0), "{p:?} is off the pin");
            on_wall += usize::from(!on_end);
        }
        assert!(on_wall > 0, "the wall's rulings are 40 long");
    }
}
