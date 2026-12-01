//! Difference of oriented, piecewise-planar source boundaries. The result is a
//! faceted boundary, not a reconstruction of an editable analytic solid.

use super::geometry::{bounds_of, boxes_overlap};
use crate::Vec3;
use std::collections::BTreeMap;

type Tri = [u32; 3];
type P = [f64; 3];

pub use super::mesh::Refusal;

type Result<T> = std::result::Result<T, Refusal>;

fn vertices(points: &[P], [a, b, c]: Tri) -> Result<[Vec3; 3]> {
    let get = |i: u32| {
        points
            .get(i as usize)
            .copied()
            .map(Vec3::from)
            .ok_or(Refusal::Invalid)
    };
    Ok([get(a)?, get(b)?, get(c)?])
}

fn edges([a, b, c]: Tri) -> [(u32, u32); 3] {
    [(a, b), (b, c), (c, a)]
}

fn reverse([a, b, c]: Tri) -> Tri {
    [a, c, b]
}

/// Orient each edge-connected sheet consistently. Only a closed component is
/// flipped as a whole; the sign of the volume of an open sheet is not meaningful.
pub fn orient(points: &[P], triangles: &mut [Tri]) -> Result<()> {
    if !points.iter().flatten().all(|c| c.is_finite()) {
        return Err(Refusal::Invalid);
    }
    let key = |(a, b): (u32, u32)| (a.min(b), a.max(b));
    let mut uses: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for (i, &tri) in triangles.iter().enumerate() {
        vertices(points, tri)?;
        for edge in edges(tri) {
            uses.entry(key(edge)).or_default().push(i);
        }
    }
    let mut seen = vec![false; triangles.len()];
    for start in 0..triangles.len() {
        if std::mem::replace(seen.get_mut(start).ok_or(Refusal::Invalid)?, true) {
            continue;
        }
        let mut stack = vec![start];
        let mut members = Vec::new();
        let mut closed = true;
        while let Some(at) = stack.pop() {
            members.push(at);
            for edge in edges(*triangles.get(at).ok_or(Refusal::Invalid)?) {
                let Some(&[one, other]) = uses.get(&key(edge)).map(Vec::as_slice) else {
                    closed = false;
                    continue;
                };
                let next = if one == at { other } else { one };
                if std::mem::replace(seen.get_mut(next).ok_or(Refusal::Invalid)?, true) {
                    if edges(*triangles.get(next).ok_or(Refusal::Invalid)?).contains(&edge) {
                        return Err(Refusal::Invalid);
                    }
                    continue;
                }
                let n = triangles.get_mut(next).ok_or(Refusal::Invalid)?;
                if edges(*n).contains(&edge) {
                    *n = reverse(*n);
                }
                stack.push(next);
            }
        }
        if closed {
            // Use source order both for choosing the reference point and summing.
            members.sort_unstable();
            let mut origin = None;
            let mut volume = 0.;
            for &i in &members {
                let [a, b, c] = vertices(points, *triangles.get(i).ok_or(Refusal::Invalid)?)?;
                let o = *origin.get_or_insert(a);
                volume += (a - o).dot((b - o).cross(c - o));
            }
            if volume < 0. {
                for i in members {
                    let t = triangles.get_mut(i).ok_or(Refusal::Invalid)?;
                    *t = reverse(*t);
                }
            }
        }
    }
    Ok(())
}

/// Discard fragments of insufficient doubled area after sewing their vertices.
pub fn remove_slivers(points: &[P], triangles: &mut Vec<Tri>, minimum: f64) -> Result<()> {
    if !minimum.is_finite() || minimum < 0. {
        return Err(Refusal::Invalid);
    }
    let mut kept = Vec::new();
    kept.try_reserve_exact(triangles.len())
        .map_err(|_| Refusal::Limit)?;
    for &tri in triangles.iter() {
        let [a, b, c] = vertices(points, tri)?;
        if (b - a).cross(c - a).length() > minimum {
            kept.push(tri);
        }
    }
    *triangles = kept;
    Ok(())
}

#[derive(Clone, Copy)]
struct Plane {
    normal: Vec3,
    at: f64,
}
impl Plane {
    fn flip(&mut self) {
        self.normal = -self.normal;
        self.at = -self.at;
    }
}

struct Piece {
    corners: Vec<Vec3>,
    plane: Plane,
}

fn pieces(points: &[P], triangles: &[Tri], origin: Vec3) -> Result<Vec<Piece>> {
    let mut out = Vec::new();
    for &tri in triangles {
        let [a, b, c] = vertices(points, tri)?.map(|p| p - origin);
        let normal = (b - a).cross(c - a);
        let size = normal.length();
        if !size.is_finite() {
            return Err(Refusal::Invalid);
        }
        if size == 0. {
            continue;
        }
        let normal = normal / size;
        out.push(Piece {
            corners: vec![a, b, c],
            plane: Plane {
                normal,
                at: normal.dot(a),
            },
        });
    }
    Ok(out)
}

#[derive(Default)]
struct Sorted {
    facing: Vec<Piece>,
    against: Vec<Piece>,
    front: Vec<Piece>,
    back: Vec<Piece>,
}

struct Work {
    left: usize,
    on: f64,
}
impl Work {
    fn partition(&mut self, plane: Plane, pieces: Vec<Piece>) -> Result<Sorted> {
        let mut out = Sorted::default();
        for piece in pieces {
            self.left = self
                .left
                .checked_sub(piece.corners.len())
                .ok_or(Refusal::Limit)?;
            let side = |p: Vec3| {
                let distance = plane.normal.dot(p) - plane.at;
                if distance > self.on {
                    1u8
                } else if distance < -self.on {
                    2
                } else {
                    0
                }
            };
            match piece.corners.iter().fold(0, |mask, &p| mask | side(p)) {
                0 if plane.normal.dot(piece.plane.normal) > 0. => out.facing.push(piece),
                0 => out.against.push(piece),
                1 => out.front.push(piece),
                2 => out.back.push(piece),
                _ => {
                    let mut front = Vec::new();
                    let mut back = Vec::new();
                    for (&a, &b) in piece
                        .corners
                        .iter()
                        .zip(piece.corners.iter().cycle().skip(1))
                    {
                        let (sa, sb) = (side(a), side(b));
                        if sa != 2 {
                            front.push(a);
                        }
                        if sa != 1 {
                            back.push(a);
                        }
                        if sa | sb == 3 {
                            let along = (plane.at - plane.normal.dot(a)) / plane.normal.dot(b - a);
                            let cross = a + (b - a) * along;
                            front.push(cross);
                            back.push(cross);
                        }
                    }
                    if front.len() >= 3 {
                        out.front.push(Piece {
                            corners: front,
                            plane: piece.plane,
                        });
                    }
                    if back.len() >= 3 {
                        out.back.push(Piece {
                            corners: back,
                            plane: piece.plane,
                        });
                    }
                }
            }
        }
        Ok(out)
    }
}

#[derive(Default)]
struct Node {
    plane: Option<Plane>,
    faces: Vec<Piece>,
    front: Option<usize>,
    back: Option<usize>,
}

// Plane order is data-dependent. Use heap indices for traversal **and destruction**.
struct Tree(Vec<Node>);
impl Tree {
    fn new(faces: Vec<Piece>, work: &mut Work) -> Result<Self> {
        let mut tree = Self(vec![Node::default()]);
        tree.add(faces, work)?;
        Ok(tree)
    }
    fn add(&mut self, faces: Vec<Piece>, work: &mut Work) -> Result<()> {
        let mut stack = vec![(0, faces)];
        while let Some((id, faces)) = stack.pop() {
            let Some(first) = faces.first() else { continue };
            let node = self.0.get_mut(id).ok_or(Refusal::Invalid)?;
            let plane = *node.plane.get_or_insert(first.plane);
            let s = work.partition(plane, faces)?;
            node.faces.extend(s.facing);
            node.faces.extend(s.against);
            for (front, pieces) in [(false, s.back), (true, s.front)] {
                if pieces.is_empty() {
                    continue;
                }
                let len = self.0.len();
                let current = self.0.get_mut(id).ok_or(Refusal::Invalid)?;
                let link = if front {
                    &mut current.front
                } else {
                    &mut current.back
                };
                let child = *link.get_or_insert(len);
                if child == len {
                    self.0.push(Node::default());
                }
                stack.push((child, pieces));
            }
        }
        Ok(())
    }
    fn invert(&mut self) {
        for node in &mut self.0 {
            if let Some(p) = &mut node.plane {
                p.flip();
            }
            for piece in &mut node.faces {
                piece.plane.flip();
                piece.corners.reverse();
            }
            std::mem::swap(&mut node.front, &mut node.back);
        }
    }
    fn outside(&self, pieces: Vec<Piece>, work: &mut Work) -> Result<Vec<Piece>> {
        let mut kept = Vec::new();
        let mut stack = vec![(Some(0), pieces)];
        while let Some((id, pieces)) = stack.pop() {
            if pieces.is_empty() {
                continue;
            }
            let Some(id) = id else {
                kept.extend(pieces);
                continue;
            };
            let n = self.0.get(id).ok_or(Refusal::Invalid)?;
            let Some(p) = n.plane else {
                kept.extend(pieces);
                continue;
            };
            let mut s = work.partition(p, pieces)?;
            if n.back.is_some() {
                s.back.extend(s.against);
                stack.push((n.back, s.back));
            }
            s.front.extend(s.facing);
            stack.push((n.front, s.front));
        }
        Ok(kept)
    }
    fn clip_to(&mut self, other: &Self, work: &mut Work) -> Result<()> {
        for node in &mut self.0 {
            node.faces = other.outside(std::mem::take(&mut node.faces), work)?;
        }
        Ok(())
    }
    fn into_faces(mut self) -> Result<Vec<Piece>> {
        let mut stack = vec![0];
        let mut faces = Vec::new();
        while let Some(id) = stack.pop() {
            let node = self.0.get_mut(id).ok_or(Refusal::Invalid)?;
            faces.append(&mut node.faces);
            stack.extend(node.back);
            stack.extend(node.front);
        }
        Ok(faces)
    }
}

/// No overlap, or the boundary that remains (which may have no faces).
pub enum Difference {
    /// The original source boundary can be kept.
    Unchanged,
    /// Facets to sew using the caller's source-point tolerance.
    Facets {
        /// One copy of the vertices of each retained convex polygon.
        positions: Vec<P>,
        /// Fans over those polygons, in source traversal order.
        triangles: Vec<Tri>,
    },
}

/// Subtract already oriented source facets, working about a local origin. `on` is the
/// point-to-plane tolerance in source units. `budget` bounds the cumulative number of
/// polygon corners classified, including fragments created during partitioning.
pub fn subtract(
    left: (&[P], &[Tri]),
    right: (&[P], &[Tri]),
    on: f64,
    budget: usize,
) -> Result<Difference> {
    if !on.is_finite() || on <= 0. {
        return Err(Refusal::Invalid);
    }
    for points in [left.0, right.0] {
        if !points.iter().flatten().all(|c| c.is_finite()) {
            return Err(Refusal::Invalid);
        }
    }
    if left.1.is_empty() || right.1.is_empty() {
        return Ok(Difference::Unchanged);
    }
    let (Some((lo, hi)), Some(other)) = (
        bounds_of(left.0.iter().copied()),
        bounds_of(right.0.iter().copied()),
    ) else {
        return Ok(Difference::Unchanged);
    };
    if !boxes_overlap((lo, hi), other, on) {
        return Ok(Difference::Unchanged);
    }
    let origin = (Vec3::from(lo) + Vec3::from(hi)) / 2.;
    let mut work = Work { left: budget, on };
    let mut a = Tree::new(pieces(left.0, left.1, origin)?, &mut work)?;
    let mut b = Tree::new(pieces(right.0, right.1, origin)?, &mut work)?;
    a.invert();
    a.clip_to(&b, &mut work)?;
    b.clip_to(&a, &mut work)?;
    b.invert();
    b.clip_to(&a, &mut work)?;
    b.invert();
    a.add(b.into_faces()?, &mut work)?;
    a.invert();
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for f in a.into_faces()? {
        let start = u32::try_from(positions.len()).map_err(|_| Refusal::Limit)?;
        let count = u32::try_from(f.corners.len()).map_err(|_| Refusal::Limit)?;
        start.checked_add(count).ok_or(Refusal::Limit)?;
        positions.extend(f.corners.into_iter().map(|p| (p + origin).to_array()));
        for k in 2..count {
            triangles.push([start, start + k - 1, start + k]);
        }
    }
    Ok(Difference::Facets {
        positions,
        triangles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    #[test]
    fn an_empty_operand_has_no_boundary_to_subtract() {
        let points = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let faces = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        assert!(matches!(
            subtract((&points, &[]), (&points, &faces), 1e-8, 10000),
            Ok(Difference::Unchanged)
        ));
        assert!(matches!(
            subtract((&points, &faces), (&points, &[]), 1e-8, 10000),
            Ok(Difference::Unchanged)
        ));
    }

    #[test]
    fn a_resolved_small_cutter_keeps_all_its_planes() {
        let points = [[0., 0., 0.], [1e-3, 0., 0.], [0., 1e-3, 0.], [0., 0., 1e-3]];
        let cutter = [
            [1e-4, 1e-4, 1e-4],
            [1.1e-4, 1e-4, 1e-4],
            [1e-4, 1.1e-4, 1e-4],
            [1e-4, 1e-4, 1.1e-4],
        ];
        let faces = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let Difference::Facets {
            positions,
            triangles,
        } = subtract((&points, &faces), (&cutter, &faces), 1e-8, 100000).unwrap()
        else {
            panic!("the interior cutter must leave a cavity");
        };
        let mesh = super::super::mesh::Mesh::new(positions, triangles);
        let expected = (1e-9 - 1e-15) / 6.;
        assert!(
            (mesh.volume_mm3() - expected).abs() < 1e-24,
            "{}",
            mesh.volume_mm3()
        );
    }

    #[test]
    fn contradictory_sheet_orientation_is_refused() {
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        for i in 0..3 {
            let a = f64::from(i) * std::f64::consts::TAU / 3.;
            for width in [-1., 1.] {
                points.push([
                    (3. + width * det::cos(a / 2.)) * det::cos(a),
                    (3. + width * det::cos(a / 2.)) * det::sin(a),
                    width * det::sin(a / 2.),
                ]);
            }
            let (a, b) = (2 * i, 2 * i + 1);
            let (c, d) = if i == 2 { (1, 0) } else { (a + 2, b + 2) };
            triangles.extend([[a, b, d], [a, d, c]]);
        }
        assert_eq!(orient(&points, &mut triangles), Err(Refusal::Invalid));
    }

    #[test]
    fn a_budget_refusal_is_not_an_empty_solid() {
        let points = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let faces = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let t = (points.as_slice(), faces.as_slice());
        assert!(matches!(subtract(t, t, 1e-5, 1), Err(Refusal::Limit)));
        assert!(
            matches!(subtract(t,t,1e-5,10000),Ok(Difference::Facets{triangles,..}) if triangles.is_empty())
        );
        assert_eq!(orient(&points, &mut [[0, 1, 4]]), Err(Refusal::Invalid));
    }
}
