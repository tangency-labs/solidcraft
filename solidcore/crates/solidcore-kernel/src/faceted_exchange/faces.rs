//! Recover planar polygons from source facets at the consumer's precision, including
//! open sheets. An ambiguous boundary remains as its original facets; an analytic
//! surface is never inferred from samples.

use super::boundary::{coincident_vertices, resolvable_rings};
use crate::Vec3;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// Oriented polygon over [`Faces::points`].
#[derive(Debug, Clone, PartialEq)]
pub struct Polygon {
    /// Outer boundary runs counter-clockwise looking at the front of the face.
    pub outer: Vec<u32>,
    /// Hole boundaries run clockwise.
    pub holes: Vec<Vec<u32>>,
}

/// Compact points and polygons, in source order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Faces {
    /// Points ordered by first use in a polygon.
    pub points: Vec<[f64; 3]>,
    /// Polygon boundaries over those points.
    pub polygons: Vec<Polygon>,
}

impl Faces {
    /// Whether all faces can be written as single triangles.
    pub fn all_triangles(&self) -> bool {
        self.polygons
            .iter()
            .all(|p| p.outer.len() == 3 && p.holes.is_empty())
    }
}

/// Why no polygon set could be produced.
#[derive(Debug, thiserror::Error)]
pub enum FaceRefusal {
    /// Precision must be positive and finite.
    #[error("invalid facet precision")]
    Precision,
    /// A source facet references a non-finite coordinate.
    #[error("non-finite facet coordinate")]
    Coordinate,
    /// Point identifiers must fit the source facet representation.
    #[error("too many facet vertices for 32-bit indices")]
    Capacity,
    /// The intermediate polygon graph refers to a missing facet or vertex.
    #[error("inconsistent source facet graph")]
    Topology,
}

type Tri = [u32; 3];
type Edge = (u32, u32);
type Result<T> = std::result::Result<T, FaceRefusal>;

fn edges([a, b, c]: Tri) -> [Edge; 3] {
    [(a, b), (b, c), (c, a)]
}

fn corners<T: Copy>(values: &[T], [a, b, c]: Tri) -> Option<[T; 3]> {
    Some([
        *values.get(a as usize)?,
        *values.get(b as usize)?,
        *values.get(c as usize)?,
    ])
}

struct Facet {
    source: Tri,
    joined: Tri,
    points: [Vec3; 3],
    normal: Vec3,
    size: f64,
    facing: Option<Vec3>,
    thin: bool,
}

/// Twice the oriented area about the first vertex, to retain precision far from the origin.
fn area_vector(points: &[[f64; 3]], ring: &[u32]) -> Option<Vec3> {
    let origin = Vec3::from(*points.get(*ring.first()? as usize)?);
    let local = |i: u32| Some(Vec3::from(*points.get(i as usize)?) - origin);
    let mut area = Vec3::ZERO;
    for (&a, &b) in ring.iter().zip(ring.iter().skip(1)) {
        area += local(a)?.cross(local(b)?);
    }
    Some(area)
}

fn outline(
    points: &[[f64; 3]],
    members: &[&Facet],
    interior: impl Fn(Edge) -> bool,
    normal: Vec3,
) -> Option<Polygon> {
    let mut open: HashMap<Edge, usize> = HashMap::new();
    let mut source = HashMap::new();
    for face in members {
        for (joined, own) in face.joined.into_iter().zip(face.source) {
            let first = source.entry(joined).or_insert(own);
            *first = (*first).min(own);
        }
        for (a, b) in edges(face.joined) {
            if interior((a, b)) {
                continue;
            }
            match open.get_mut(&(b, a)) {
                Some(n) if *n > 0 => *n -= 1,
                _ => *open.entry((a, b)).or_default() += 1,
            }
        }
    }
    let mut next = BTreeMap::new();
    for ((a, b), count) in open {
        if count > 1 || (count == 1 && next.insert(a, b).is_some()) {
            return None;
        }
    }
    let (mut outer, mut holes) = (None, Vec::new());
    while let Some((start, mut at)) = next.pop_first() {
        let mut ring = vec![start];
        while at != start {
            ring.push(at);
            at = next.remove(&at)?;
        }
        if ring.len() < 3 {
            return None;
        }
        let own: Vec<u32> = ring
            .into_iter()
            .map(|k| source.get(&k).copied())
            .collect::<Option<_>>()?;
        let turn = area_vector(points, &own)?.dot(normal);
        if turn > 0. {
            if outer.replace(own).is_some() {
                return None;
            }
        } else if turn < 0. {
            holes.push(own);
        } else {
            return None;
        }
    }
    Some(Polygon {
        outer: outer?,
        holes,
    })
}

/// Incrementally fitted plane about a local origin, weighted by twice each facet's area.
struct Plane {
    origin: Vec3,
    way: Vec3,
    area: f64,
    middle: Vec3,
}

impl Plane {
    fn add(&mut self, f: &Facet) {
        let [a, b, c] = f.points.map(|p| p - self.origin);
        self.way += f.normal;
        self.middle += ((a + b + c) * f.size) / 3.;
        self.area += f.size;
    }
    fn off(&self, p: Vec3) -> f64 {
        ((p - self.origin) - self.middle / self.area).dot(self.way) / self.way.length()
    }
}

/// Coalesce adjacent, consistently oriented facets within one tenth of `precision`.
/// Invalid source indices and facets whose corners coincide at this tolerance carry
/// no face. A region whose rings cannot be resolved retains its facets, including a
/// thin rim which would otherwise close an opening. Output preserves each sheet's
/// own vertices even when connectivity is tested on nearby representatives.
pub fn flat_faces(positions: &[[f64; 3]], triangles: &[Tri], precision: f64) -> Result<Faces> {
    let flat = precision / 10.;
    if !precision.is_finite() || flat <= 0. {
        return Err(FaceRefusal::Precision);
    }
    let mut ids = HashMap::new();
    let mut points = Vec::new();
    let mut named = Vec::new();
    for &t in triangles {
        let Some([a, b, c]) = corners(positions, t) else {
            continue;
        };
        let mut name = |p: [f64; 3]| -> Result<u32> {
            if !p.iter().all(|c| c.is_finite()) {
                return Err(FaceRefusal::Coordinate);
            }
            let key = p.map(|x| (x + 0.).to_bits());
            if let Some(&known) = ids.get(&key) {
                return Ok(known);
            }
            let id = u32::try_from(points.len()).map_err(|_| FaceRefusal::Capacity)?;
            points.push(p);
            ids.insert(key, id);
            Ok(id)
        };
        named.push([name(a)?, name(b)?, name(c)?]);
    }
    let one = coincident_vertices(&points, flat);
    let mut facets = Vec::new();
    let mut owners: HashMap<Edge, Option<usize>> = HashMap::new();
    for source in named {
        let [a, b, c] = corners(&one, source).ok_or(FaceRefusal::Topology)?;
        if a == b || b == c || c == a {
            continue;
        }
        let to_id = |k| u32::try_from(k).map_err(|_| FaceRefusal::Capacity);
        let joined = [to_id(a)?, to_id(b)?, to_id(c)?];
        let xyz = corners(&points, source)
            .ok_or(FaceRefusal::Topology)?
            .map(Vec3::from);
        let [a, b, c] = xyz;
        let normal = (b - a).cross(c - a);
        let size = normal.length();
        let longest = [b - a, c - b, a - c]
            .into_iter()
            .map(Vec3::length_squared)
            .fold(0., f64::max);
        for edge in edges(joined) {
            owners
                .entry(edge)
                .and_modify(|owner| *owner = None)
                .or_insert(Some(facets.len()));
        }
        facets.push(Facet {
            source,
            joined,
            points: xyz,
            normal,
            size,
            facing: (size.is_finite() && size > 1e-12 * longest).then(|| normal / size),
            thin: size < precision * longest.sqrt(),
        });
    }
    let across = |(a, b): Edge| -> Option<usize> {
        owners.get(&(a, b)).copied().flatten()?;
        owners.get(&(b, a)).copied().flatten()
    };
    let mut order: Vec<_> = facets.iter().enumerate().collect();
    order.sort_by(|(_, a), (_, b)| b.size.total_cmp(&a.size));
    let mut visited = HashSet::new();
    let mut regions = BTreeMap::new();
    for (seed, f) in order {
        if !visited.insert(seed) {
            continue;
        }
        let mut first = seed;
        let mut members = vec![(seed, f)];
        if let Some(normal) = f.facing {
            let mut plane = Plane {
                origin: f.points[0],
                way: Vec3::ZERO,
                area: 0.,
                middle: Vec3::ZERO,
            };
            plane.add(f);
            let mut queue = VecDeque::from([f]);
            while let Some(t) = queue.pop_front() {
                for next in edges(t.joined).into_iter().filter_map(across) {
                    if visited.contains(&next) {
                        continue;
                    }
                    let neighbor = facets.get(next).ok_or(FaceRefusal::Topology)?;
                    if neighbor.points.iter().all(|&p| plane.off(p).abs() <= flat)
                        && neighbor.facing.is_none_or(|n| n.dot(normal) > 0.)
                    {
                        visited.insert(next);
                        first = first.min(next);
                        members.push((next, neighbor));
                        queue.push_back(neighbor);
                        plane.add(neighbor);
                    }
                }
            }
        }
        regions.insert(first, (members, f.facing));
    }
    let triangle = |t: &Facet| Polygon {
        outer: t.source.to_vec(),
        holes: Vec::new(),
    };
    let mut polygons = Vec::new();
    for (members, normal) in regions.into_values() {
        let Some(normal) = normal.filter(|_| members.len() > 1) else {
            polygons.extend(members.into_iter().map(|(_, f)| triangle(f)));
            continue;
        };
        let merge = |group: &[(usize, &Facet)]| {
            let (_, first) = group.first()?;
            let mut plane = Plane {
                origin: first.points[0],
                way: Vec3::ZERO,
                area: 0.,
                middle: Vec3::ZERO,
            };
            for (_, face) in group {
                plane.add(face);
            }
            if !group
                .iter()
                .all(|(_, face)| face.points.iter().all(|&p| plane.off(p).abs() <= flat))
            {
                return None;
            }
            let ids: HashSet<_> = group.iter().map(|(i, _)| *i).collect();
            let faces: Vec<_> = group.iter().map(|(_, f)| *f).collect();
            let p = outline(
                &points,
                &faces,
                |edge| across(edge).is_some_and(|id| ids.contains(&id)),
                normal,
            )?;
            resolvable_rings(
                &points,
                std::iter::once(p.outer.as_slice()).chain(p.holes.iter().map(Vec::as_slice)),
                precision,
            )
            .then_some(p)
        };
        if let Some(p) = merge(&members) {
            polygons.push(p);
            continue;
        }
        let ids: HashSet<_> = members.iter().map(|(i, _)| *i).collect();
        let (rim, rest): (Vec<_>, Vec<_>) = members.iter().copied().partition(|(_, f)| {
            f.thin
                && edges(f.joined)
                    .iter()
                    .any(|e| !across(*e).is_some_and(|i| ids.contains(&i)))
        });
        if let Some(p) = (!rim.is_empty() && rest.len() > 1)
            .then(|| merge(&rest))
            .flatten()
        {
            polygons.push(p);
            polygons.extend(rim.into_iter().map(|(_, f)| triangle(f)));
        } else {
            polygons.extend(members.into_iter().map(|(_, f)| triangle(f)));
        }
    }
    let mut kept = Vec::new();
    let mut renumbered = HashMap::new();
    for p in &mut polygons {
        for id in p.outer.iter_mut().chain(p.holes.iter_mut().flatten()) {
            if let Some(&k) = renumbered.get(id) {
                *id = k;
            } else {
                let k = u32::try_from(kept.len()).map_err(|_| FaceRefusal::Capacity)?;
                kept.push(*points.get(*id as usize).ok_or(FaceRefusal::Topology)?);
                renumbered.insert(*id, k);
                *id = k;
            }
        }
    }
    Ok(Faces {
        points: kept,
        polygons,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_corners_not_connectivity_representatives_define_planarity() {
        let mut points: Vec<_> = (0..=13).map(|k| [0., 0., f64::from(k) * 0.08]).collect();
        points.extend([[10., 0., 0.], [10., 10., 0.], [0., 10., 0.]]);
        let mut triangles: Vec<_> = (0..13).map(|k| [k; 3]).collect();
        triangles.extend([[13, 14, 15], [13, 15, 16]]);
        let faces = flat_faces(&points, &triangles, 1.).unwrap();
        assert_eq!(faces.polygons.len(), 2, "{faces:?}");
        assert!(faces.all_triangles());
        assert!(faces.points.contains(&[0., 0., 1.04]));
    }
}
