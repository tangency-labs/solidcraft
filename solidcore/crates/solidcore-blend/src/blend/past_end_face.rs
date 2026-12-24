//! A convex round whose end passes over the wall it should end on: the round carried on past the
//! wall, as if what the wall belongs to stood there later (tangency-labs/solidcraft#38845).
//!
//! Not upstream (solidcore's). A convex round (one that takes material off) along the rim where a
//! flat face and a second face meet ends at the wall of something that stands on the flat face (a
//! boss), where the rim ends at the wall's foot. The round's contact on the second face runs below
//! the flat face, where nothing of the wall is left, so the End extends the wall's surface down to
//! it. A wall that falls away there (a boss on its side, its flanks widest below the flat face, or
//! a flank that slopes) meets that contact further along the rim than its foot. Where the rim's
//! edge at the foot is shorter than that, its round has no end on the wall, and is refused
//! ([`crate::blend::fillet_executive::NoRoomReason::EndPassesOverEndFace`]), though the round of
//! the next edge of the chain reaches it.
//!
//! [`plan`] decides where that applies. The application then:
//!
//! 1. cuts the body off at the flat face's plane ([`PastEndFace::level`]): the boss is gone and
//!    the rim runs on through where it stood;
//! 2. rounds the picked edges and their run-on on that body, and takes what the round took off;
//! 3. leaves out of it what lies in the material of each wall, its surface carried on
//!    ([`EndedAt::material`]), and keeps the pieces at the picked edges;
//! 4. cuts those pieces from the body as it was.
//!
//! So the round is the one on the body without the boss, up to the wall's own surface carried on,
//! as every round that ends on such a wall is.

use crate::blend::fill_past_rim::{exact_implicit_of, SQUARE};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::past_opening::{same_implicit, support, Support, FIND};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::implicit::Implicit;
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, SolidError};

const OP: &str = "blend::past_end_face::plan";

/// A wall the round ends on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndedAt {
    /// The wall's material, its surface carried on past the body.
    pub material: Support,
    /// The far end of the wall's foot on the flat face. The round must stay clear of it: a foot
    /// that ends within the round has more round behind the wall.
    pub foot: Point3,
}

/// Where a convex round is carried on past the walls it ends on, and the solids that build it
/// (the module's steps).
#[derive(Debug, Clone, PartialEq)]
pub struct PastEndFace {
    /// What lies behind the flat face the walls stand on.
    pub level: Support,
    /// The walls, one for each end of the chain that has one.
    pub ends: Vec<EndedAt>,
    /// The body's tolerance for finding the edges again
    /// ([`crate::blend::past_opening::edges_through`]).
    pub tolerance: f64,
}

/// The edge of `wall` that ends at `v` and is shared with `side`.
fn edge_at(b: &Brep, v: VertexId, wall: FaceId, side: FaceId) -> Result<Option<EdgeId>> {
    for e in crate::topology::face::p4::edges(b, wall, None, false, None)? {
        let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
        if ends.contains(&Some(v)) && edge::faces(b, e, None)?.contains(&side) {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// The wall the chain ends on at the end `v` of its edge `e`, with the edge of its foot and the
/// flat face it stands on: three faces meet at `v`, and the wall meets one of the edge's two in a
/// concave edge and the other in a convex one. `None` for any other end.
fn wall_at(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    v: VertexId,
) -> Result<Option<(FaceId, EdgeId, FaceId)>> {
    let sides = edge::faces(b, e, None)?;
    let [s0, s1] = *sides.as_slice() else {
        return Ok(None);
    };
    let others: Vec<FaceId> = vertex::faces(b, v)?
        .into_iter()
        .filter(|f| *f != s0 && *f != s1)
        .collect();
    let [wall] = *others.as_slice() else {
        return Ok(None);
    };
    let (Some(e0), Some(e1)) = (edge_at(b, v, wall, s0)?, edge_at(b, v, wall, s1)?) else {
        return Ok(None);
    };
    Ok(
        match (is_concave_edge(k, b, e0)?, is_concave_edge(k, b, e1)?) {
            (true, false) => Some((wall, e0, s0)),
            (false, true) => Some((wall, e1, s1)),
            _ => None,
        },
    )
}

/// The material of `f` beside its edge `e` ([`support`]).
fn material(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    e: EdgeId,
    corners: &[Point3],
    reach: f64,
) -> Result<Option<Support>> {
    let Some(u) = edge::edgeuse_of_face(b, e, Some(f))? else {
        return Ok(None);
    };
    let t = b.edge(e)?.interval.evaluate(0.5);
    support(k, b, f, u, t, corners, reach)
}

/// Where a round along the chain `edges`, each of them convex, is carried on past the walls it
/// ends on. `None` where no end of the chain has such a wall, where the walls stand on faces that
/// are not one plane, or where a wall is no plane, cylinder, or cone.
///
/// # Errors
/// [`SolidError::InvalidInput`] for no edges; the kernel's errors reading the faces, edges and
/// surfaces.
pub fn plan(k: &Kernel, b: &mut Brep, edges: &[EdgeId]) -> Result<Option<PastEndFace>> {
    if edges.is_empty() {
        return Err(SolidError::invalid_input(OP, "there is an edge"));
    }
    let bounds = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?;
    let size = bounds.size().length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let mut met: Vec<(VertexId, EdgeId, usize)> = Vec::new();
    for &e in edges {
        if is_concave_edge(k, b, e)? {
            return Ok(None);
        }
        for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
            .into_iter()
            .flatten()
        {
            match met.iter_mut().find(|(w, _, _)| *w == v) {
                Some((_, _, n)) => *n += 1,
                None => met.push((v, e, 1)),
            }
        }
    }
    // the box the solids reach past, a body's size out every way
    let corners: Vec<Point3> = (0..8)
        .map(|i| {
            Point3::new(
                if i & 1 == 0 {
                    bounds.min.x - size
                } else {
                    bounds.max.x + size
                },
                if i & 2 == 0 {
                    bounds.min.y - size
                } else {
                    bounds.max.y + size
                },
                if i & 4 == 0 {
                    bounds.min.z - size
                } else {
                    bounds.max.z + size
                },
            )
        })
        .collect();
    let reach = 6.0 * size;
    let near = size * FIND;
    let mut level: Option<(Implicit, Support)> = None;
    let mut ends = Vec::new();
    for (v, e, n) in met {
        if n != 1 {
            continue;
        }
        let Some((wall, foot, flat)) = wall_at(k, b, e, v)? else {
            continue;
        };
        let Some(plane @ Implicit::Plane { .. }) = exact_implicit_of(k, b, flat)? else {
            return Ok(None);
        };
        match &level {
            Some((other, _)) => {
                if !same_implicit(other, &plane, (size * SQUARE).max(1e-9), size) {
                    return Ok(None);
                }
            }
            None => {
                let Some(behind) = material(k, b, flat, foot, &corners, reach)? else {
                    return Ok(None);
                };
                level = Some((plane, behind));
            }
        }
        let Some(material) = material(k, b, wall, foot, &corners, reach)? else {
            return Ok(None);
        };
        let far = [edge::start_vertex(b, foot)?, edge::end_vertex(b, foot)?]
            .into_iter()
            .flatten()
            .find(|w| *w != v);
        let Some(far) = far else {
            return Ok(None);
        };
        ends.push(EndedAt {
            material,
            foot: vertex::point(b, far)?,
        });
    }
    Ok(level.map(|(_, level)| PastEndFace {
        level,
        ends,
        tolerance: near,
    }))
}

/// Whether a body of volume `whole` less the pieces of volumes `taken` can be one of volume
/// `left`: a boolean can come back closed and short of a strip, or with one left standing. What
/// may be off is a ten-millionth of the body and a ten-thousandth of the pieces, more than faces
/// moved by the boolean's tolerance and the measuring come to.
#[must_use]
pub fn makes_up(whole: f64, taken: &[f64], left: f64) -> bool {
    let taken: f64 = taken.iter().sum();
    (whole - taken - left).abs() <= 1e-7 * whole.abs() + 1e-4 * taken.abs()
}

#[cfg(test)]
mod tests {
    use super::makes_up;

    /// A body of 1000 less pieces of 2 and 1 is one of 997, give or take 1e-4 and 3e-4.
    #[test]
    fn a_cut_that_lost_a_strip_does_not_make_up_the_whole() {
        assert!(makes_up(1000.0, &[2.0, 1.0], 997.0));
        assert!(makes_up(1000.0, &[2.0, 1.0], 997.000_3));
        assert!(!makes_up(1000.0, &[2.0, 1.0], 997.001));
        assert!(!makes_up(1000.0, &[2.0, 1.0], 996.0));
        assert!(!makes_up(1000.0, &[2.0, 1.0], f64::NAN));
    }
}
