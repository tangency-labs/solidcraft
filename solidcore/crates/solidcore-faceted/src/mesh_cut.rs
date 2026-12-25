//! Open plane cuts of a mesh body's own indexed triangles. A point on the cut is
//! identified by a vertex or the two ends of a crossed edge. Never apply this to
//! a solid's display tessellation.

use crate::mesh_reduce::{difference, grow, orient2, product, LEAST_EXACT_PRODUCT};
use crate::{Result, SolidError, Vec3};
use std::collections::HashMap;

const OPERATION: &str = "mesh.cut";
const MEMORY: &str = "not enough memory for the mesh cut";
const AMBIGUOUS: &str = "the cut branches at a mesh edge or vertex; move the plane slightly";
const COLLAPSED: &str = "the cut would produce a collapsed triangle; move the plane slightly";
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

/// Connected contours created by the cut, counted once even when both sides are kept.
#[derive(Clone, Copy, Debug, Default)]
pub struct Contours {
    /// Closed contours, including those around holes.
    pub loops: usize,
    /// Unclosed contours, e.g. where the plane meets an open boundary.
    pub chains: usize,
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
        let [x, y, z] = (q - p).cross(r - p).to_array().map(f64::abs);
        let axis = if x >= y && x >= z {
            0
        } else if y >= z {
            1
        } else {
            2
        };
        let sign = orient2(a, b, c, axis)
            .filter(|s| *s != 0)
            .ok_or_else(|| invalid("degenerate or numerically uncertain source triangle"))?;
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

// One open path per pair of endpoints. An interior vertex is marked with None:
// a third incident segment makes the continuation ambiguous. No traversal or
// recursion, even for one long cut through a scan.
#[derive(Default)]
struct Paths {
    // The flag records a one-segment path. Repeating it is a doubled
    // triangle edge, not a closed loop.
    ends: HashMap<Key, Option<(Key, bool)>>,
    loops: usize,
}

impl Paths {
    fn join(&mut self, a: Key, b: Key) -> Result<()> {
        self.ends.try_reserve(2).map_err(|_| invalid(MEMORY))?;
        let (left, short) = self
            .ends
            .insert(a, None)
            .unwrap_or(Some((a, false)))
            .ok_or_else(|| invalid(AMBIGUOUS))?;
        let (right, _) = self
            .ends
            .insert(b, None)
            .unwrap_or(Some((b, false)))
            .ok_or_else(|| invalid(AMBIGUOUS))?;
        if left == b {
            if short {
                return Err(invalid(AMBIGUOUS));
            }
            self.loops += 1;
        } else {
            let single = left == a && right == b;
            self.ends.insert(left, Some((right, single)));
            self.ends.insert(right, Some((left, single)));
        }
        Ok(())
    }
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

/// Split an indexed mesh in its own coordinates at a plane through the given origin.
/// A shared point has one index, even where adjacent triangles use different
/// corner normals. The triangle limit applies to the source and each output.
/// Returns an error on a miss, ambiguous topology, cancellation, or oversized
/// input/output. Edges shared by opposite sides form part of the cut. Edges
/// touched from only one side do not. No old opening is filled.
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
    let mut positive = (!matches!(keep, Keep::Negative)).then(Builder::default);
    let mut negative = (!matches!(keep, Keep::Positive)).then(Builder::default);
    let mut paths = Paths::default();
    let mut along = HashMap::<Key, u8>::new();
    for (index, &[i, j, k]) in triangles.iter().enumerate() {
        if index % 1024 == 0 && cancelled() {
            return Err(SolidError::cancelled(OPERATION));
        }
        let corner = |id: u32, at: usize| {
            let &point = positions
                .get(id as usize)
                .ok_or_else(|| invalid("mesh triangle refers to a missing vertex"))?;
            let point = Vec3::from(point);
            let distance =
                signed_distance(point, origin, normal).ok_or_else(|| invalid(UNCERTAIN))?;
            let shading = normals
                .get(index)
                .and_then(|n| n.get(at))
                .copied()
                .map(Vec3::from);
            if point.is_undef() || shading.is_some_and(|n| n.is_undef() || n == Vec3::ZERO) {
                return Err(invalid("invalid mesh corner"));
            }
            Ok(Corner {
                key: [id, id],
                point,
                normal: shading,
                distance,
            })
        };
        let tri = [corner(i, 0)?, corner(j, 1)?, corner(k, 2)?];
        let winding = Winding::of(tri)?;
        let above = tri.iter().any(|c| c.distance > 0.0);
        let below = tri.iter().any(|c| c.distance < 0.0);
        if !above && !below {
            return Err(invalid(
                "a triangle lies in the cutting plane; move the plane slightly",
            ));
        }
        let [a, b, c] = tri;
        if !above || !below {
            // An entire edge may already be on the plane. Count it once, only
            // when triangles on both sides share that same edge.
            for (p, q) in [(a, b), (b, c), (c, a)] {
                if p.distance == 0.0 && q.distance == 0.0 {
                    let x = p.key[0];
                    let y = q.key[0];
                    along.try_reserve(1).map_err(|_| invalid(MEMORY))?;
                    let sides = along.entry([x.min(y), x.max(y)]).or_default();
                    let side = if above { 1 } else { 2 };
                    match *sides {
                        0 => *sides = side,
                        1 | 2 => {
                            if *sides != side {
                                paths.join(p.key, q.key)?;
                            }
                            *sides = 3;
                        }
                        _ => return Err(invalid(AMBIGUOUS)),
                    }
                }
            }
            if let Some(builder) = if above { &mut positive } else { &mut negative } {
                builder.emit(tri, limit)?;
            }
            continue;
        }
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
        let mut section = ring.iter().filter(|v| v.distance == 0.0);
        paths.join(
            section.next().ok_or_else(|| invalid(AMBIGUOUS))?.key,
            section.next().ok_or_else(|| invalid(AMBIGUOUS))?.key,
        )?;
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
    if cancelled() {
        return Err(SolidError::cancelled(OPERATION));
    }
    if paths.ends.is_empty() {
        return Err(invalid("the plane does not cut through the mesh"));
    }
    let contours = Contours {
        loops: paths.loops,
        chains: paths.ends.values().filter(|end| end.is_some()).count() / 2,
    };
    Ok(Cut {
        positive: positive.map(|b| b.piece),
        negative: negative.map(|b| b.piece),
        contours,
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
}
