//! Plane cuts of a mesh body's own indexed triangles, open or filled ([`cap`]). A point on
//! the cut is identified by a vertex or the two ends of a crossed edge. Never apply this to
//! a solid's display tessellation.
//!
//! A vertex nearer the plane than single precision tells apart lies on it ([`on_plane`]), so
//! a plane through the corners of a face cuts along that face and leaves no sliver. A
//! triangle in the plane goes with the material behind it: to the negative side where it
//! faces along the normal, else to the positive side.

pub mod cap;

use crate::faceted_exchange::{mesh::Refusal, winding::orient_like_source};
use crate::mesh_reduce::{difference, grow, orient2, product, LEAST_EXACT_PRODUCT};
use crate::{Result, SolidError, Vec3};
use std::collections::HashMap;

const OPERATION: &str = "mesh.cut";
const MEMORY: &str = "not enough memory for the mesh cut";
const AMBIGUOUS: &str = "the plane crosses doubled triangles; repair the mesh first";
const COLLAPSED: &str = "the cut would produce a collapsed triangle; move the plane slightly";
const NO_AREA: &str = "a triangle without area crosses the plane; move the plane slightly";
const MISSING: &str = "mesh triangle refers to a missing vertex";
const UNCERTAIN: &str = "uncertain mesh vertex relative to the cutting plane";

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OPERATION, reason)
}

/// An open mesh with local vertex indices, in the source frame.
#[derive(Debug, Default, PartialEq)]
pub struct Piece {
    /// Only the points used by the retained triangles.
    pub positions: Vec<[f64; 3]>,
    /// Wound like the input triangles.
    pub triangles: Vec<[u32; 3]>,
    /// Independent shading normals when present on the source.
    pub normals: Vec<[[f64; 3]; 3]>,
}

impl Piece {
    /// Whether every edge has two triangles and they are wound opposite ways along it. The
    /// triangles keep the winding they have.
    pub fn is_closed(&self) -> std::result::Result<bool, Refusal> {
        let mut turned = false;
        let closed = orient_like_source(&mut self.triangles.clone(), |_| turned = true)?;
        Ok(closed && !turned)
    }
}

/// Connected contours created by the cut, counted once even when both sides are kept.
#[derive(Clone, Copy, Debug, Default)]
pub struct Contours {
    /// Closed contours, including those around holes.
    pub loops: usize,
    /// Unclosed contours, e.g. where the plane meets an open boundary.
    pub chains: usize,
    /// Points where more than two contour ends meet. The contours end there as chains.
    pub branches: usize,
}

/// One contour of the cut, in the direction the positive piece's triangles run along it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rim {
    /// Its points in order. A closed one does not repeat the first.
    pub points: Vec<[f64; 3]>,
    /// The contour is a loop.
    pub closed: bool,
    /// An end of it is a point where more than two contour ends meet.
    pub branched: bool,
    // The triangles along it are wound alike, so it has one direction.
    oriented: bool,
    // Its points in the pieces, empty for a piece that is not kept.
    positive: Vec<u32>,
    negative: Vec<u32>,
}

/// Which sides of the oriented plane to return.
#[derive(Clone, Copy)]
pub enum Keep {
    /// Towards the normal.
    Positive,
    /// Opposite the normal.
    Negative,
    /// Positive first, then negative.
    Both,
}

/// A cut with its requested sides and the contours along which they meet.
#[derive(Debug)]
pub struct Cut {
    /// Side towards the normal.
    pub positive: Option<Piece>,
    /// Side opposite the normal.
    pub negative: Option<Piece>,
    /// The new cut alone, excluding pre-existing open boundaries.
    pub contours: Contours,
    /// Its contours: the loops and chains [`Contours`] counts.
    pub rims: Vec<Rim>,
}

// [i, i] is an original vertex, [i, j] with i < j a crossing.
type Key = [u32; 2];

#[derive(Clone, Copy)]
struct Corner {
    key: Key,
    point: Vec3,
    normal: Option<Vec3>,
    distance: f64,
}

impl Corner {
    // The distance found while sorting the corners is only sure of its sign. Where
    // an edge crosses the plane, its size places the new point.
    fn measured(self, origin: Vec3, normal: Vec3) -> Result<Self> {
        let distance =
            exact_distance(self.point, origin, normal).ok_or_else(|| invalid(UNCERTAIN))?;
        Ok(Self { distance, ..self })
    }

    // Always interpolate in the same order, even across a shading seam with
    // opposite edge traversal. The nearer endpoint avoids rounding t up to 1.
    fn crossing(self, other: Self) -> Result<Self> {
        let (a, b) = if (self.distance.abs(), self.key) < (other.distance.abs(), other.key) {
            (self, other)
        } else {
            (other, self)
        };
        let i = a.key[0];
        let j = b.key[0];
        let t = a.distance / (a.distance - b.distance);
        let point = a.point + (b.point - a.point) * t;
        if point.is_undef() || point == a.point || point == b.point {
            return Err(invalid(COLLAPSED));
        }
        let normal = match (a.normal, b.normal) {
            (Some(x), Some(y)) => Some(
                (x + (y - x) * t)
                    .length_and_unit()
                    .ok_or_else(|| invalid("ambiguous mesh shading normal at the cut"))?
                    .1,
            ),
            _ => None,
        };
        Ok(Self {
            key: [i.min(j), i.max(j)],
            point,
            normal,
            distance: 0.0,
        })
    }
}

// A rounded intersection very close to a corner can turn a sliver inside out.
// Compare the exact projected winding against the original triangle.
#[derive(Clone, Copy)]
struct Winding {
    axis: usize,
    sign: i8,
}

impl Winding {
    fn of(corners: [Corner; 3]) -> Result<Self> {
        let [p, q, r] = corners.map(|v| v.point);
        let [a, b, c] = [p, q, r].map(Vec3::to_array);
        let axis = dominant((q - p).cross(r - p));
        let sign = orient2(a, b, c, axis)
            .filter(|s| *s != 0)
            .ok_or_else(|| invalid(NO_AREA))?;
        Ok(Self { axis, sign })
    }

    fn matches(self, corners: [Corner; 3]) -> bool {
        let [a, b, c] = corners.map(|p| p.point.to_array());
        orient2(a, b, c, self.axis) == Some(self.sign)
    }
}

#[derive(Default)]
struct Builder {
    vertices: HashMap<Key, u32>,
    piece: Piece,
}

impl Builder {
    fn index(&mut self, corner: Corner) -> Result<u32> {
        if let Some(&i) = self.vertices.get(&corner.key) {
            return Ok(i);
        }
        self.vertices.try_reserve(1).map_err(|_| invalid(MEMORY))?;
        self.piece
            .positions
            .try_reserve(1)
            .map_err(|_| invalid(MEMORY))?;
        let i = u32::try_from(self.piece.positions.len()).map_err(|_| invalid(MEMORY))?;
        self.vertices.insert(corner.key, i);
        self.piece.positions.push(corner.point.to_array());
        Ok(i)
    }

    fn emit(&mut self, corners: [Corner; 3], limit: usize) -> Result<()> {
        let [a, b, c] = corners;
        if self.piece.triangles.len() >= limit {
            return Err(invalid("a cut mesh would exceed the triangle limit"));
        }
        let tri = [self.index(a)?, self.index(b)?, self.index(c)?];
        self.piece
            .triangles
            .try_reserve(1)
            .map_err(|_| invalid(MEMORY))?;
        self.piece.triangles.push(tri);
        if let [Some(a), Some(b), Some(c)] = corners.map(|x| x.normal) {
            self.piece
                .normals
                .try_reserve(1)
                .map_err(|_| invalid(MEMORY))?;
            self.piece.normals.push([a, b, c].map(Vec3::to_array));
        }
        Ok(())
    }
}

// A point of the contours, with the segments that end at it. The first two are named: a
// contour passes only where there are no more.
struct Node {
    key: Key,
    point: [f64; 3],
    links: [usize; 2],
    ends: usize,
}

struct Segment {
    ends: [usize; 2],
    // Its two triangles are wound against each other.
    mixed: bool,
    used: bool,
}

// The segments the plane cuts, each in the direction the positive piece runs along it.
#[derive(Default)]
struct Section {
    at: HashMap<Key, usize>,
    nodes: Vec<Node>,
    segments: Vec<Segment>,
}

impl Section {
    fn node(&mut self, key: Key, point: [f64; 3]) -> Result<usize> {
        if let Some(&at) = self.at.get(&key) {
            return Ok(at);
        }
        self.at.try_reserve(1).map_err(|_| invalid(MEMORY))?;
        self.nodes.try_reserve(1).map_err(|_| invalid(MEMORY))?;
        let at = self.nodes.len();
        self.at.insert(key, at);
        self.nodes.push(Node {
            key,
            point,
            links: [usize::MAX; 2],
            ends: 0,
        });
        Ok(at)
    }

    // `sheets` is how many surfaces the mesh has along the segment: one, unless more than two
    // triangles share the edge, and then no contour passes its ends.
    fn add(
        &mut self,
        from: (Key, Vec3),
        to: (Key, Vec3),
        mixed: bool,
        sheets: usize,
    ) -> Result<()> {
        let ends = [
            self.node(from.0, from.1.to_array())?,
            self.node(to.0, to.1.to_array())?,
        ];
        self.segments.try_reserve(1).map_err(|_| invalid(MEMORY))?;
        let id = self.segments.len();
        for end in ends {
            if let Some(node) = self.nodes.get_mut(end) {
                if let Some(link) = node.links.get_mut(node.ends) {
                    *link = id;
                }
                node.ends += if sheets > 1 { 3 } else { 1 };
            }
        }
        self.segments.push(Segment {
            ends,
            mixed,
            used: false,
        });
        Ok(())
    }

    fn ends_at(&self, node: usize) -> usize {
        self.nodes.get(node).map_or(0, |n| n.ends)
    }

    // Follow the contour from `start` along `segment` to its end, or back round to `start`.
    fn walk(&mut self, mut segment: usize, start: usize) -> Result<(Vec<usize>, Rim)> {
        let mut path = vec![start];
        let mut here = start;
        let mut rim = Rim::default();
        let (mut along, mut against) = (false, false);
        while let Some(step) = self.segments.get_mut(segment).filter(|s| !s.used) {
            step.used = true;
            let [from, to] = step.ends;
            let next = if from == here { to } else { from };
            *(if from == here {
                &mut along
            } else {
                &mut against
            }) = true;
            if step.mixed {
                (along, against) = (true, true);
            }
            if next == start && self.ends_at(next) == 2 {
                rim.closed = true;
                break;
            }
            path.try_reserve(1).map_err(|_| invalid(MEMORY))?;
            path.push(next);
            if self.ends_at(next) != 2 {
                break;
            }
            here = next;
            let links = self.nodes.get(next).map_or([usize::MAX; 2], |n| n.links);
            segment = if links[0] == segment {
                links[1]
            } else {
                links[0]
            };
        }
        // There and back again: the same two triangles twice.
        if rim.closed && path.len() < 3 {
            return Err(invalid(AMBIGUOUS));
        }
        rim.oriented = !(along && against);
        if against && !along {
            path.reverse();
        }
        rim.branched = [path.first(), path.last()]
            .into_iter()
            .flatten()
            .any(|&n| self.ends_at(n) > 2);
        Ok((path, rim))
    }

    // The contours in the order their first segments were cut: the chains, then the loops.
    fn rims(
        mut self,
        positive: Option<&Builder>,
        negative: Option<&Builder>,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<(Contours, Vec<Rim>)> {
        let mut contours = Contours {
            branches: self.nodes.iter().filter(|n| n.ends > 2).count(),
            ..Contours::default()
        };
        let mut rims = Vec::new();
        for chains in [true, false] {
            for id in 0..self.segments.len() {
                if id % 1024 == 0 && cancelled() {
                    return Err(SolidError::cancelled(OPERATION));
                }
                let Some(step) = self.segments.get(id).filter(|s| !s.used) else {
                    continue;
                };
                let end = step.ends.into_iter().find(|&n| self.ends_at(n) != 2);
                let start = match end {
                    Some(end) => end,
                    None if chains => continue,
                    None => step.ends[0],
                };
                let (path, mut rim) = self.walk(id, start)?;
                let nodes = || path.iter().filter_map(|&n| self.nodes.get(n));
                rim.points = nodes().map(|n| n.point).collect();
                for (piece, ids) in [(positive, &mut rim.positive), (negative, &mut rim.negative)] {
                    if let Some(piece) = piece {
                        *ids = nodes()
                            .filter_map(|n| piece.vertices.get(&n.key).copied())
                            .collect();
                    }
                }
                *(if rim.closed {
                    &mut contours.loops
                } else {
                    &mut contours.chains
                }) += 1;
                rims.try_reserve(1).map_err(|_| invalid(MEMORY))?;
                rims.push(rim);
            }
        }
        Ok((contours, rims))
    }
}

// A mesh edge in the plane, from one of its triangles.
struct Along {
    key: Key,
    // The triangle runs from the edge's lower vertex index to the higher.
    up: bool,
    above: bool,
}

// The edges the plane runs along: those with triangles on both sides are cut.
fn cut_along(mut edges: Vec<Along>, positions: &[[f64; 3]], section: &mut Section) -> Result<()> {
    edges.sort_by_key(|e| e.key);
    for edge in edges.chunk_by(|a, b| a.key == b.key) {
        let above = edge.iter().find(|e| e.above);
        let below = edge.iter().find(|e| !e.above);
        let (Some(above), Some(below)) = (above, below) else {
            continue;
        };
        let [i, j] = above.key;
        let end = |id: u32| {
            positions
                .get(id as usize)
                .map(|&p| ([id, id], Vec3::from(p)))
                .ok_or_else(|| invalid(MISSING))
        };
        let (from, to) = if above.up {
            (end(i)?, end(j)?)
        } else {
            (end(j)?, end(i)?)
        };
        section.add(from, to, above.up == below.up, edge.len().div_ceil(2))?;
    }
    Ok(())
}

/// Authored mesh with optional, independent per-triangle corner normals.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    /// Mesh body vertex positions.
    pub positions: &'a [[f64; 3]],
    /// Source winding and connectivity.
    pub triangles: &'a [[u32; 3]],
    /// Empty for a flat-shaded mesh.
    pub normals: &'a [[[f64; 3]; 3]],
}

// The rounded distance and a bound on its error. The three subtractions, products
// and two additions round by less than 8 eps times the sum of the product
// magnitudes in the normal range.
fn rounded_distance(point: Vec3, origin: Vec3, normal: Vec3) -> (f64, f64) {
    let v = point - origin;
    let [x, y, z] = [v.x * normal.x, v.y * normal.y, v.z * normal.z];
    let bound = 8.0 * f64::EPSILON * (x.abs() + y.abs() + z.abs()) + 8.0 * f64::MIN_POSITIVE;
    (x + y + z, bound)
}

// The distance to within a few units in the last place, by the same exact
// expansions as mesh reduction. An empty expansion is an exact zero, never a
// tolerance band across the cut. The largest term alone can be far off when the
// next one nearly cancels it, so add them all, smallest first. A product too small
// to be exact is left out, and the distance is certain only where all of those
// together are below its last place.
fn exact_distance(point: Vec3, origin: Vec3, normal: Vec3) -> Option<f64> {
    let mut exact = Vec::new();
    let mut left_out = 0.0;
    for ((a, b), n) in point
        .to_array()
        .into_iter()
        .zip(origin.to_array())
        .zip(normal.to_array())
    {
        if a != b && n != 0.0 {
            for part in difference(a, b)? {
                if (part * n).abs() < LEAST_EXACT_PRODUCT {
                    left_out += LEAST_EXACT_PRODUCT;
                    continue;
                }
                for term in product(&[part], &[n])? {
                    exact = grow(&exact, term)?;
                }
            }
        }
    }
    let distance: f64 = exact.into_iter().fold(0.0, |sum, term| sum + term);
    (left_out == 0.0 || left_out < distance.abs() * f64::EPSILON).then_some(distance)
}

// Which side of the plane, for every corner: only the sign is certain. The exact
// expansions are left to the corners near the plane.
fn signed_distance(point: Vec3, origin: Vec3, normal: Vec3) -> Option<f64> {
    let (d, bound) = rounded_distance(point, origin, normal);
    if d.abs() > bound {
        Some(d)
    } else {
        exact_distance(point, origin, normal)
    }
}

/// How near the plane a vertex lies on it, for a mesh with coordinates up to `extent`. Mesh
/// files hold single-precision coordinates, and a placed plane is rounded too: a corner meant
/// to be on the plane is off by up to this. Never more than a tenth of a micrometre.
pub fn on_plane(extent: f64) -> f64 {
    (extent * f64::from(f32::EPSILON) * 0.5).min(1e-4)
}

// The signed distance of every vertex, zero for one on the plane. NaN where its side cannot be
// told, which only a triangle that uses it refuses.
fn distances(
    positions: &[[f64; 3]],
    origin: Vec3,
    normal: Vec3,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<f64>> {
    let extent = positions
        .iter()
        .flatten()
        .filter(|x| x.is_finite())
        .fold(0.0, |most: f64, x| most.max(x.abs()));
    let band = on_plane(extent) * normal.length();
    let mut out = Vec::new();
    out.try_reserve_exact(positions.len())
        .map_err(|_| invalid(MEMORY))?;
    for (id, &point) in positions.iter().enumerate() {
        if id % 1024 == 0 && cancelled() {
            return Err(SolidError::cancelled(OPERATION));
        }
        let distance = signed_distance(point.into(), origin, normal).unwrap_or(f64::NAN);
        out.push(if distance.abs() <= band {
            0.0
        } else {
            distance
        });
    }
    Ok(out)
}

// Whether a triangle in the plane faces along the normal. One without area does by default:
// both sides are the same for it, as its corners are in the cut either way.
fn faces_along(tri: [Corner; 3], normal: Vec3) -> bool {
    let axis = dominant(normal);
    let [a, b, c] = tri.map(|c| c.point.to_array());
    let along = normal.to_array().get(axis).is_some_and(|x| *x > 0.0);
    match orient2(a, b, c, axis) {
        Some(sign) if sign != 0 => (sign > 0) == along,
        _ => true,
    }
}

// The largest coordinate of a direction: the one to leave out to look along it.
fn dominant(v: Vec3) -> usize {
    let [x, y, z] = v.to_array().map(f64::abs);
    if x >= y && x >= z {
        0
    } else if y >= z {
        1
    } else {
        2
    }
}

/// Split an indexed mesh in its own coordinates at a plane through the given origin.
/// A shared point has one index, even where adjacent triangles use different
/// corner normals. The triangle limit applies to the source and each output.
/// Returns an error on a miss, doubled triangles in the cut, a crossed triangle without area,
/// cancellation, or oversized input/output. Triangles the plane does not cross are kept as
/// they are. Edges shared by opposite sides form part of the cut. Edges touched from only one
/// side do not. No old opening is filled.
pub fn cut(
    source: Source<'_>,
    origin: [f64; 3],
    normal: [f64; 3],
    keep: Keep,
    limit: usize,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Cut> {
    let Source {
        positions,
        triangles,
        normals,
    } = source;
    let origin = Vec3::from(origin);
    let normal = Vec3::from(normal);
    if origin.is_undef() || normal.is_undef() || normal == Vec3::ZERO {
        return Err(invalid(
            "give the cutting plane a finite origin and a nonzero normal",
        ));
    }
    if triangles.len() > limit || (!normals.is_empty() && normals.len() != triangles.len()) {
        return Err(invalid(
            "mesh exceeds the triangle limit or has mismatched shading normals",
        ));
    }
    let distances = distances(positions, origin, normal, &mut cancelled)?;
    let mut positive = (!matches!(keep, Keep::Negative)).then(Builder::default);
    let mut negative = (!matches!(keep, Keep::Positive)).then(Builder::default);
    let mut section = Section::default();
    let mut along = Vec::<Along>::new();
    for (index, &[i, j, k]) in triangles.iter().enumerate() {
        if index % 1024 == 0 && cancelled() {
            return Err(SolidError::cancelled(OPERATION));
        }
        let corner = |id: u32, at: usize| {
            let (Some(&point), Some(&distance)) =
                (positions.get(id as usize), distances.get(id as usize))
            else {
                return Err(invalid(MISSING));
            };
            let point = Vec3::from(point);
            let shading = normals
                .get(index)
                .and_then(|n| n.get(at))
                .copied()
                .map(Vec3::from);
            if point.is_undef() || shading.is_some_and(|n| n.is_undef() || n == Vec3::ZERO) {
                return Err(invalid("invalid mesh corner"));
            }
            if distance.is_nan() {
                return Err(invalid(UNCERTAIN));
            }
            Ok(Corner {
                key: [id, id],
                point,
                normal: shading,
                distance,
            })
        };
        let tri = [corner(i, 0)?, corner(j, 1)?, corner(k, 2)?];
        let mut above = tri.iter().any(|c| c.distance > 0.0);
        let below = tri.iter().any(|c| c.distance < 0.0);
        if !above && !below {
            above = !faces_along(tri, normal);
        }
        let [a, b, c] = tri;
        if !above || !below {
            // An entire edge may already be on the plane. It is cut only when triangles on
            // both sides share it, which is known once every triangle is read.
            for (p, q) in [(a, b), (b, c), (c, a)] {
                let (x, y) = (p.key[0], q.key[0]);
                if p.distance == 0.0 && q.distance == 0.0 && x != y {
                    along.try_reserve(1).map_err(|_| invalid(MEMORY))?;
                    along.push(Along {
                        key: [x.min(y), x.max(y)],
                        up: x < y,
                        above,
                    });
                }
            }
            if let Some(builder) = if above { &mut positive } else { &mut negative } {
                builder.emit(tri, limit)?;
            }
            continue;
        }
        let winding = Winding::of(tri)?;
        // Insert crossings in winding order, retaining the on-plane corners
        // once. Filtering this ring gives a triangle or quad on either side.
        let mut ring = [a; 5];
        let mut count = 0;
        for (p, q) in [(a, b), (b, c), (c, a)] {
            *ring.get_mut(count).ok_or_else(|| invalid(AMBIGUOUS))? = p;
            count += 1;
            if (p.distance > 0.0 && q.distance < 0.0) || (p.distance < 0.0 && q.distance > 0.0) {
                let crossing = p
                    .measured(origin, normal)?
                    .crossing(q.measured(origin, normal)?)?;
                *ring.get_mut(count).ok_or_else(|| invalid(AMBIGUOUS))? = crossing;
                count += 1;
            }
        }
        let ring = ring.get(..count).ok_or_else(|| invalid(AMBIGUOUS))?;
        // The positive piece runs back from where the ring leaves its side to where it enters.
        let on = |at: usize| ring.get(at % count).filter(|v| v.distance == 0.0);
        let rises = |at: usize| ring.get((at + 1) % count).is_some_and(|v| v.distance > 0.0);
        let enter = (0..count).filter(|&at| rises(at)).find_map(on);
        let leave = (0..count).filter(|&at| !rises(at)).find_map(on);
        let (Some(enter), Some(leave)) = (enter, leave) else {
            return Err(invalid(COLLAPSED));
        };
        section.add((leave.key, leave.point), (enter.key, enter.point), false, 1)?;
        for (builder, sign) in [(&mut positive, 1.0), (&mut negative, -1.0)] {
            let Some(builder) = builder else { continue };
            let mut fan = ring.iter().copied().filter(|v| v.distance * sign >= 0.0);
            let first = fan.next().ok_or_else(|| invalid(COLLAPSED))?;
            let mut prev = fan.next().ok_or_else(|| invalid(COLLAPSED))?;
            for next in fan {
                let triangle = [first, prev, next];
                if !winding.matches(triangle) {
                    return Err(invalid(COLLAPSED));
                }
                builder.emit(triangle, limit)?;
                prev = next;
            }
        }
    }
    cut_along(along, positions, &mut section)?;
    if cancelled() {
        return Err(SolidError::cancelled(OPERATION));
    }
    if section.segments.is_empty() {
        return Err(invalid("the plane does not cut through the mesh"));
    }
    let (contours, rims) = section.rims(positive.as_ref(), negative.as_ref(), &mut cancelled)?;
    Ok(Cut {
        positive: positive.map(|b| b.piece),
        negative: negative.map(|b| b.piece),
        contours,
        rims,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const Z: [f64; 3] = [0., 0., 1.];

    #[test]
    fn a_plate_with_a_through_hole_has_two_matching_open_rims() {
        // Outer square 4 x 4, inner square 2 x 2, thickness 2.
        let mut positions = Vec::new();
        for z in [-1., 1.] {
            for r in [2., 1.] {
                positions.extend([[-r, -r, z], [r, -r, z], [r, r, z], [-r, r, z]]);
            }
        }
        let mut triangles = Vec::new();
        let mut quad = |a, b, c, d| triangles.extend([[a, b, c], [a, c, d]]);
        for i in 0..4 {
            let j = (i + 1) % 4;
            quad(i, j, j + 8, i + 8);
            quad(j + 4, i + 4, i + 12, j + 12);
            quad(i + 8, j + 8, j + 12, i + 12);
            quad(j, i, i + 4, j + 4);
        }
        let source = Source {
            positions: &positions,
            triangles: &triangles,
            normals: &[],
        };
        let result = cut(source, [0.; 3], Z, Keep::Both, 32, || false).unwrap();
        assert_eq!((result.contours.loops, result.contours.chains), (2, 0));
        let mut rims = Vec::new();
        for (piece, side) in [
            (result.positive.unwrap(), 1.),
            (result.negative.unwrap(), -1.),
        ] {
            assert_eq!(piece.triangles.len(), 32);
            assert!(piece.positions.iter().all(|p| p[2] * side >= 0.));
            let mut rim: Vec<_> = piece
                .positions
                .iter()
                .filter(|p| p[2] == 0.)
                .map(|p| p.map(f64::to_bits))
                .collect();
            rim.sort_unstable();
            assert_eq!(rim.len(), 16);
            rims.push(rim);
            let mut area = 0.;
            for face in piece.triangles {
                let [a, b, c] = face.map(|id| Vec3::from(piece.positions[id as usize]));
                assert!(a.z != 0. || b.z != 0. || c.z != 0.);
                let double_area = (b - a).cross(c - a).length();
                assert!(double_area > 0.);
                area += double_area * 0.5;
            }
            // One annular end (16-4), outer walls (16), inner walls (8).
            assert_eq!(area, 36.);
        }
        assert_eq!(rims[0], rims[1]);
    }

    #[test]
    fn an_oblique_plane_distinguishes_a_corner_from_cancellation() {
        let n = Vec3::new(1., 1., -1.);
        let corner = Vec3::new(1., 0., 1.);
        let next = Vec3::new(1., f64::EPSILON / 4., 1.);
        assert_eq!(next.dot(n), 0.);
        assert_eq!(signed_distance(corner, Vec3::ZERO, n), Some(0.));
        assert_eq!(
            signed_distance(next, Vec3::ZERO, n),
            Some(f64::EPSILON / 4.)
        );
        let source = Source {
            positions: &[[0.; 3], [1., 0., 1.], [1., 0., -1.]],
            triangles: &[[0, 1, 2]],
            normals: &[],
        };
        let result = cut(source, [0.; 3], Z, Keep::Both, 1, || false).unwrap();
        assert_eq!((result.contours.loops, result.contours.chains), (0, 1));
        for piece in [result.positive.unwrap(), result.negative.unwrap()] {
            assert_eq!(piece.triangles.len(), 1);
            assert!(piece.positions.contains(&[0.; 3]));
            assert!(piece.positions.contains(&[1., 0., 0.]));
        }
    }

    // The cut's own points (those not in the source), the same on both pieces.
    fn rim(source: Source<'_>, origin: [f64; 3], normal: [f64; 3]) -> Vec<[f64; 3]> {
        let result = cut(source, origin, normal, Keep::Both, 6, || false).unwrap();
        let [above, below] = [result.positive, result.negative].map(|piece| {
            let mut points = piece.unwrap().positions;
            points.retain(|p| !source.positions.contains(p));
            points.sort_by(|a, b| a[2].total_cmp(&b[2]));
            points
        });
        assert_eq!(above, below);
        above
    }

    #[test]
    fn a_far_plane_origin_does_not_move_the_cut() {
        // Both origins lie on x + y = 0. From the far one 101 - 1e16 rounds to the
        // next even number, so the plain sum gives 100, not 101.
        let normal = [1., 1., 0.];
        let far = [1e16, -1e16, 0.];
        let right = Vec3::new(101., 0., 0.);
        assert_eq!(rounded_distance(right, far.into(), normal.into()).0, 100.);
        assert_eq!(exact_distance(right, far.into(), normal.into()), Some(101.));
        // x runs from -100 to 101, so the plane meets the slanted edge 100/201 of
        // the way along, where z has risen by the same share of 100.
        let slanted = 100. * (100. / 201.);
        let corners = [[0., 0., 0.], [0., 0., slanted], [0., 0., 100.]];
        // The slanted edge joins vertices 0 and 2: run 2 to 0, then 0 to 2, then
        // both ways by the two triangles that share it.
        for (triangles, count) in [
            (&[[0, 1, 2]][..], 2),
            (&[[0, 2, 1]][..], 2),
            (&[[0, 1, 2], [0, 2, 3]][..], 3),
        ] {
            let source = Source {
                positions: &[
                    [-100., 0., 0.],
                    [101., 0., 0.],
                    [101., 0., 100.],
                    [-100., 0., 100.],
                ],
                triangles,
                normals: &[],
            };
            for origin in [[0.; 3], far] {
                assert_eq!(rim(source, origin, normal), corners[..count]);
            }
        }
    }

    #[test]
    fn a_product_below_the_exact_range_is_left_out_only_where_it_cannot_tell() {
        // y * 1e-300 is too small for an exact product and shifts x = 0 by nothing.
        let normal = [1., 1e-300, 0.];
        let source = Source {
            positions: &[[-1., 1., 0.], [1., 1., 0.], [1., 1., 1.]],
            triangles: &[[0, 1, 2]],
            normals: &[],
        };
        for (point, distance) in [
            ([1., 1., 0.], Some(1.)),
            ([-1., 1., 0.], Some(-1.)),
            // Here it is all there is, so the side stays open.
            ([0., 1., 0.], None),
            // y is zero, so nothing is left out: the point lies on the plane.
            ([0., 0., 1.], Some(0.)),
        ] {
            assert_eq!(
                exact_distance(point.into(), Vec3::ZERO, normal.into()),
                distance
            );
        }
        assert_eq!(rim(source, [0.; 3], normal), [[0., 1., 0.], [0., 1., 0.5]]);
    }

    #[test]
    fn a_tangent_edge_does_not_add_a_chain_to_a_real_cut() {
        let source = Source {
            positions: &[
                [0., 0., 0.],
                [1., 0., 0.],
                [0., 1., 1.],
                [0., -1., 1.],
                [0., 2., -1.],
            ],
            triangles: &[[0, 1, 2], [1, 0, 3], [0, 2, 4]],
            normals: &[],
        };
        let sliced = cut(source, [0.; 3], Z, Keep::Negative, 3, || false).unwrap();
        assert_eq!((sliced.contours.loops, sliced.contours.chains), (0, 1));
        assert!(sliced.positive.is_none());
        assert_eq!(sliced.negative.unwrap().triangles.len(), 1);
    }

    #[test]
    fn misses_ambiguous_intersections_and_invalid_inputs_return_no_mesh() {
        let source = Source {
            positions: &[[0., 0., -1.], [1., 0., 1.], [0., 1., 1.]],
            triangles: &[[0, 1, 2]],
            normals: &[],
        };
        let slice = |mesh, origin, normal| cut(mesh, origin, normal, Keep::Both, 10, || false);
        for (origin, normal) in [
            ([0., 0., 2.], Z),
            (Z, Z),
            ([0.; 3], [0.; 3]),
            ([f64::NAN; 3], Z),
        ] {
            assert!(slice(source, origin, normal).is_err());
        }
        for mesh in [
            Source {
                triangles: &[[0, 1, 3]],
                ..source
            },
            Source {
                triangles: &[[0, 1, 2], [0, 2, 1]],
                ..source
            },
            Source {
                positions: &[[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
                ..source
            },
            Source {
                positions: &[[f64::INFINITY, 0., 0.], [1., 0., 1.], [0., 1., -1.]],
                ..source
            },
        ] {
            assert!(slice(mesh, [0.; 3], Z).is_err());
        }
        assert!(cut(source, [0.; 3], Z, Keep::Both, 10, || true)
            .unwrap_err()
            .is_cancelled());
    }

    // A closed block with a corner at the origin, two triangles a side.
    fn block(size: [f64; 3]) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let [x, y, z] = size;
        let positions = [0., z]
            .into_iter()
            .flat_map(|z| [[0., 0., z], [x, 0., z], [x, y, z], [0., y, z]])
            .collect();
        let quads = [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        let triangles = quads
            .into_iter()
            .flat_map(|[a, b, c, d]| [[a, b, c], [a, c, d]])
            .collect();
        (positions, triangles)
    }

    fn cut_both(
        positions: &[[f64; 3]],
        triangles: &[[u32; 3]],
        at: [f64; 3],
        normal: [f64; 3],
    ) -> Result<Cut> {
        let source = Source {
            positions,
            triangles,
            normals: &[],
        };
        cut(source, at, normal, Keep::Both, 1000, || false)
    }

    #[test]
    fn a_triangle_without_area_away_from_the_plane_is_kept_as_it_is() {
        // Three corners in a line, on the floor, on the roof and across the plane.
        let (mut positions, mut triangles) = block([4., 4., 2.]);
        positions.extend([[1., 1., 0.], [2., 2., 0.], [3., 3., 0.]]);
        positions.extend([[1., 1., 2.], [2., 2., 2.], [3., 3., 2.]]);
        let clean = cut_both(&positions, &triangles, [0., 0., 1.], Z).unwrap();
        triangles.extend([[8, 9, 10], [11, 12, 13]]);
        let result = cut_both(&positions, &triangles, [0., 0., 1.], Z).unwrap();
        for (piece, before) in [
            (result.positive.unwrap(), clean.positive.unwrap()),
            (result.negative.unwrap(), clean.negative.unwrap()),
        ] {
            assert_eq!(piece.triangles.len(), before.triangles.len() + 1);
            assert_eq!(piece.triangles[..before.triangles.len()], before.triangles);
        }
        positions.push([2., 2., 0.5]);
        positions.push([2., 2., 1.5]);
        triangles.push([14, 15, 15]);
        assert!(cut_both(&positions, &triangles, [0., 0., 1.], Z).is_err());
    }

    #[test]
    fn a_face_in_the_plane_goes_with_the_material_behind_it() {
        // A 4 x 4 x 1 base with a 2 x 2 x 1 boss on it, cut at the base's top.
        let mut positions = Vec::new();
        for (low, high, z) in [(0., 4., 0.), (0., 4., 1.), (1., 3., 1.), (1., 3., 2.)] {
            positions.extend([
                [low, low, z],
                [high, low, z],
                [high, high, z],
                [low, high, z],
            ]);
        }
        let mut triangles: Vec<[u32; 3]> = vec![[0, 3, 2], [0, 2, 1], [12, 13, 14], [12, 14, 15]];
        for i in 0..4 {
            let j = (i + 1) % 4;
            for k in [0, 4, 8] {
                triangles.extend([[k + i, k + j, k + j + 4], [k + i, k + j + 4, k + i + 4]]);
            }
        }
        // A corner off the plane by what single precision loses lies on it too.
        for off in [0., 1e-8, -1e-8] {
            let mut positions = positions.clone();
            positions[5][2] += off;
            for normal in [Z, [0., 0., -1.]] {
                let result = cut_both(&positions, &triangles, [0., 0., 1.], normal).unwrap();
                assert_eq!((result.contours.loops, result.contours.chains), (1, 0));
                assert_eq!(result.rims[0].points.len(), 4);
                let (mut base, mut boss) = (result.negative.unwrap(), result.positive.unwrap());
                if normal != Z {
                    std::mem::swap(&mut base, &mut boss);
                }
                // The base keeps its floor, walls and the ring round the boss.
                assert_eq!((base.triangles.len(), boss.triangles.len()), (18, 10));
                assert!(boss.positions.iter().all(|p| p[2] >= 1.));
            }
        }
        // Along the floor or the roof there is nothing on the other side.
        for z in [0., 2.] {
            assert!(cut_both(&positions, &triangles, [0., 0., z], Z).is_err());
        }
    }

    #[test]
    fn a_contour_ends_where_the_cut_branches() {
        // Three walls that meet in one upright edge, and a fourth sharing nothing with them.
        let positions = [
            [0., 0., -1.],
            [0., 0., 1.],
            [1., 0., 0.5],
            [-1., 1., 0.5],
            [-1., -1., 0.5],
            [5., 0., -1.],
            [6., 0., 1.],
            [5., 1., 1.],
        ];
        let result = cut_both(
            &positions,
            &[[0, 1, 2], [0, 1, 3], [0, 1, 4], [5, 6, 7]],
            [0.; 3],
            Z,
        );
        let result = result.unwrap();
        let contours = result.contours;
        assert_eq!(
            (contours.loops, contours.chains, contours.branches),
            (0, 4, 1)
        );
        let branched: Vec<bool> = result.rims.iter().map(|r| r.branched).collect();
        assert_eq!(branched, [true, true, true, false]);
        // The same edge in the plane.
        let flat = [
            [0., 0., 0.],
            [1., 0., 0.],
            [0., 1., 1.],
            [0., -1., 1.],
            [0., 0., -1.],
        ];
        let result = cut_both(&flat, &[[0, 1, 2], [1, 0, 3], [0, 1, 4]], [0.; 3], Z).unwrap();
        assert_eq!((result.contours.chains, result.contours.branches), (1, 2));
    }
}
