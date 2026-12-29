//! Chamfering a vertex: the corner cut off by a plane.
//!
//! Not upstream. A chamfered vertex is the corner of a body cut off by one plane: at a vertex
//! where three straight edges meet, the point `d` along each edge from the vertex is found, and
//! the plane through the three points takes away the tetrahedron between them and the vertex. The
//! three faces at the vertex are trimmed back and one planar triangle takes the corner's place.
//!
//! [`plan`] works every corner out from the vertex, its edges and the distances: the three points,
//! the plane, the tetrahedron's volume and the triangle's area (in closed form), and a tool that
//! the caller cuts from the body with a boolean. The tool is a tetrahedron grown from the corner's
//! own: its base lies on the cutting plane, twice the corner's triangle about its centroid, and its
//! apex lies past the vertex, half as far again from that centroid. It holds the corner's
//! tetrahedron, its base the corner's triangle, and only its base meets a convex corner's faces,
//! so where the material at the vertex is the corner's three faces' cone the cut takes the corner's
//! tetrahedron alone. The caller confirms that (the volume taken away is
//! [`Cut::volume`]), which refuses a concave corner and a corner whose faces are not flat.
//!
//! The distances of a corner go to its edges in this order: the edge leaving the vertex most along
//! X takes the first, the one of the other two most along Y the second, the last the third (ties
//! to the edge given first). At a box's corner the first is along X, the second along Y, the third
//! along Z.
//!
//! Every input is checked; nothing here panics. A corner that is not three straight edges, a
//! distance that is not finite, not positive or longer than its edge, a pick that is not at its
//! vertex, a vertex picked twice, and two corners whose cuts overlap on the edge between them are
//! refused with the reason ([`Refusal`]).

use crate::eval::vec::VecExt as _;
use crate::math::Vec3;

/// An edge at a corner's vertex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerEdge {
    /// The caller's index for the edge.
    pub edge: usize,
    /// The edge's other end, `None` for an edge that is not a straight line (a curve, or an edge
    /// that closes on itself).
    pub far: Option<Vec3>,
}

/// A vertex to chamfer.
#[derive(Clone, Debug, PartialEq)]
pub struct Corner {
    /// The caller's index for the vertex.
    pub vertex: usize,
    /// The point the vertex was picked at.
    pub pick: Vec3,
    /// The vertex's point.
    pub at: Vec3,
    /// The edges at the vertex.
    pub edges: Vec<CornerEdge>,
    /// The distances along its edges, in the order the module's note gives.
    pub distances: [f64; 3],
}

/// The cut of one corner ([`plan`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    /// The caller's index for the vertex.
    pub vertex: usize,
    /// The caller's indices for its edges, in the order the distances went to them.
    pub edges: [usize; 3],
    /// The point on each of [`Cut::edges`] the plane passes through.
    pub points: [Vec3; 3],
    /// The cutting plane `n · p = d`, `n` the unit normal pointing to the vertex (the chamfer
    /// face's outward normal).
    pub plane: (Vec3, f64),
    /// The tool's half-spaces `n · p <= d`, `n` outward: the first is the cutting plane's, whose
    /// face of the tool is the chamfer face.
    pub tool: [(Vec3, f64); 4],
    /// The volume of the corner's tetrahedron: a sixth of the absolute determinant of the edges'
    /// vectors from the vertex to the points.
    pub volume: f64,
    /// The area of the chamfer face, the triangle through the points.
    pub area: f64,
}

/// Why a corner is not chamfered.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The pick is farther than the reach from every vertex.
    NoVertex {
        /// The pick.
        pick: Vec3,
    },
    /// The vertex was picked twice.
    Twice {
        /// The vertex.
        at: Vec3,
    },
    /// The vertex does not have three edges.
    NotThreeEdges {
        /// The vertex.
        at: Vec3,
        /// How many edges it has.
        count: usize,
    },
    /// An edge at the vertex is not a straight line.
    Curved {
        /// The vertex.
        at: Vec3,
    },
    /// A distance is not finite or not more than 0.
    Distance {
        /// The distance.
        value: f64,
    },
    /// A distance is longer than its edge.
    TooLong {
        /// The vertex.
        at: Vec3,
        /// The distance.
        distance: f64,
        /// The edge's length.
        length: f64,
    },
    /// The three edges lie in one plane, or two of them along one line.
    Flat {
        /// The vertex.
        at: Vec3,
    },
    /// Two corners' cuts overlap on the edge between them.
    Overlap {
        /// The two vertices.
        at: [Vec3; 2],
        /// The two distances along the edge.
        distances: [f64; 2],
        /// The edge's length.
        length: f64,
    },
}

/// Two directions along one axis this close (they are unit vectors) are as much along it as each
/// other: a body turned 45 degrees has edges "as much along X" up to the rounding of its turn.
const AXIS_TIE: f64 = 1e-9;

/// A component on a grid of [`AXIS_TIE`], so equal-to-rounding components compare equal.
fn grid(v: f64) -> i64 {
    (v / AXIS_TIE).round() as i64
}

/// The edges of a corner at `at`, each with its far end, in the order its distances go to them: most
/// along X, then of the others most along Y, then the last. `None` where an edge has no length. Edges as much along an axis as each other, to [`AXIS_TIE`], go by
/// their other components (X, then Y, then Z; the absolute values, then the signed ones), then by
/// where their far ends are: never by the order the corner lists them in.
#[must_use]
pub fn ordered(at: Vec3, edges: [(usize, Vec3); 3]) -> Option<[(usize, Vec3); 3]> {
    type EdgeKey = ([i64; 3], [i64; 3], [f64; 3]);
    let dir = |p: Vec3| (p - at).normalized();
    let [(e0, f0), (e1, f1), (e2, f2)] = edges;
    let mut left = [
        Some((e0, f0, dir(f0)?)),
        Some((e1, f1, dir(f1)?)),
        Some((e2, f2, dir(f2)?)),
    ];
    let mut take = |along: fn(Vec3) -> f64| -> Option<(usize, Vec3)> {
        let most = left
            .iter()
            .flatten()
            .map(|(_, _, u)| along(*u).abs())
            .fold(f64::NEG_INFINITY, f64::max);
        let key = |(_, far, u): &(usize, Vec3, Vec3)| -> EdgeKey {
            (
                [grid(u.x.abs()), grid(u.y.abs()), grid(u.z.abs())],
                [grid(u.x), grid(u.y), grid(u.z)],
                [far.x, far.y, far.z],
            )
        };
        let mut best: Option<(usize, EdgeKey)> = None;
        for (i, item) in left.iter().enumerate() {
            let Some(item) = item else { continue };
            if along(item.2).abs() < most - AXIS_TIE {
                continue;
            }
            let a = key(item);
            let better = match best {
                None => true,
                Some((_, b)) => {
                    a.0.cmp(&b.0)
                        .then(a.1.cmp(&b.1))
                        .then_with(|| {
                            a.2.iter()
                                .zip(b.2.iter())
                                .map(|(x, y)| x.total_cmp(y))
                                .find(|o| o.is_ne())
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .is_gt()
                }
            };
            if better {
                best = Some((i, a));
            }
        }
        let (e, far, _) = left.get_mut(best?.0)?.take()?;
        Some((e, far))
    };
    let first = take(|u| u.x)?;
    let second = take(|u| u.y)?;
    let third = take(|u| u.z)?;
    Some([first, second, third])
}

/// The half-space `n · p <= d` of the face through `a`, `b` and `c` that holds `inside`.
fn side(a: Vec3, b: Vec3, c: Vec3, inside: Vec3) -> Option<(Vec3, f64)> {
    let mut n = (b - a).cross(c - a).normalized()?;
    if n.dot(inside - a) > 0.0 {
        n = -n;
    }
    Some((n, n.dot(a)))
}

/// Floating-point rounding slack when comparing a distance against an edge's length `a.dist(b)`.
/// Projects each coordinate's ULP magnitude onto the edge's own direction so an unrelated large
/// coordinate along an orthogonal axis (e.g. `x = 1e8` on a Z-aligned edge) does not widen the
/// slack, while a rotated/translated edge whose computed length reads a few ULPs short of `d`
/// still matches. Capped at a tiny share of `length` so a zero-length edge or genuinely shorter
/// distance is never absorbed.
fn length_round_tol(a: Vec3, b: Vec3, length: f64) -> f64 {
    if length <= 0.0 {
        return 0.0;
    }
    let d = b - a;
    let axis_err = d.x.abs() * a.x.abs().max(b.x.abs())
        + d.y.abs() * a.y.abs().max(b.y.abs())
        + d.z.abs() * a.z.abs().max(b.z.abs());
    let dir_scale = (axis_err / length).max(length);
    (64.0 * f64::EPSILON * dir_scale).min(1e-7 * length)
}

/// One corner's cut, the distances already checked.
fn cut(c: &Corner, reach: f64) -> Result<Cut, Refusal> {
    let at = c.at;
    if c.pick.dist(at) > reach {
        return Err(Refusal::NoVertex { pick: c.pick });
    }
    let &[e0, e1, e2] = c.edges.as_slice() else {
        return Err(Refusal::NotThreeEdges {
            at,
            count: c.edges.len(),
        });
    };
    let line = |e: CornerEdge| e.far.map(|far| (e.edge, far)).ok_or(Refusal::Curved { at });
    let edges = [line(e0)?, line(e1)?, line(e2)?];
    let [(a, pa), (b, pb), (k, pk)] = ordered(at, edges).ok_or(Refusal::Flat { at })?;
    let [d0, d1, d2] = c.distances;
    let mut points = [at; 3];
    for (slot, (far, d)) in points.iter_mut().zip([(pa, d0), (pb, d1), (pk, d2)]) {
        let length = far.dist(at);
        let tol = length_round_tol(at, far, length);
        if d > length + tol {
            return Err(Refusal::TooLong {
                at,
                distance: d,
                length,
            });
        }
        *slot = if d >= length {
            far
        } else {
            at + (far - at) * (d / length)
        };
    }
    let [p0, p1, p2] = points;
    let det = (p0 - at).dot((p1 - at).cross(p2 - at));
    let span = (p1 - p0).cross(p2 - p0);
    // The edges in one plane, or two along one line: no corner to cut.
    if det.abs() <= 1e-9 * d0 * d1 * d2 {
        return Err(Refusal::Flat { at });
    }
    let n = {
        let n = span.normalized().ok_or(Refusal::Flat { at })?;
        if n.dot(at - p0) < 0.0 {
            -n
        } else {
            n
        }
    };
    let plane = (n, n.dot(p0));
    // The tool: its base on the plane, twice the triangle about its centroid; its apex past the
    // vertex, half as far again from the centroid.
    let mid = (p0 + p1 + p2) * (1.0 / 3.0);
    let grow = |p: Vec3| mid + (p - mid) * 2.0;
    let (q0, q1, q2) = (grow(p0), grow(p1), grow(p2));
    let apex = at + (at - mid) * 0.5;
    let base = (-n, -n.dot(p0));
    let tool = [
        base,
        side(apex, q0, q1, q2).ok_or(Refusal::Flat { at })?,
        side(apex, q1, q2, q0).ok_or(Refusal::Flat { at })?,
        side(apex, q2, q0, q1).ok_or(Refusal::Flat { at })?,
    ];
    Ok(Cut {
        vertex: c.vertex,
        edges: [a, b, k],
        points,
        plane,
        tool,
        volume: det.abs() / 6.0,
        area: span.len() / 2.0,
    })
}

/// The cut of each corner of `corners`, in order. `reach` is how far a pick may lie from its
/// vertex. Two corners on the two ends of one edge are refused where their distances along it
/// overlap (their sum exceeds the edge's length).
///
/// # Errors
/// The first [`Refusal`] met, corner by corner.
pub fn plan(corners: &[Corner], reach: f64) -> Result<Vec<Cut>, Refusal> {
    let mut cuts: Vec<Cut> = Vec::new();
    for c in corners {
        for d in c.distances {
            if !d.is_finite() || d <= 0.0 {
                return Err(Refusal::Distance { value: d });
            }
        }
        if !c.at.is_finite() || !c.pick.is_finite() || !reach.is_finite() || reach < 0.0 {
            return Err(Refusal::NoVertex { pick: c.pick });
        }
        if cuts.iter().any(|k| k.vertex == c.vertex) {
            return Err(Refusal::Twice { at: c.at });
        }
        let made = cut(c, reach)?;
        for k in &cuts {
            let Some(theirs) = corners.iter().find(|o| o.vertex == k.vertex) else {
                continue;
            };
            for (i, e) in made.edges.iter().enumerate() {
                let Some(j) = k.edges.iter().position(|x| x == e) else {
                    continue;
                };
                let (Some(&mine), Some(&other)) = (c.distances.get(i), theirs.distances.get(j))
                else {
                    continue;
                };
                let length = c.at.dist(theirs.at);
                let tol = length_round_tol(c.at, theirs.at, length);
                if mine + other > length + tol {
                    return Err(Refusal::Overlap {
                        at: [theirs.at, c.at],
                        distances: [other, mine],
                        length,
                    });
                }
            }
        }
        cuts.push(made);
    }
    Ok(cuts)
}
