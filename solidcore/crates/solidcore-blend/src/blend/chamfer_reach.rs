//! How far from its edges a chamfer can change a part, and what of the part lies beyond that: the
//! check that a chamfer kept the right side of the cut.
//!
//! Not upstream (solidcore's, tangency-labs/solidcraft#43332). A chamfer cuts a part in two, the
//! corner at the edge and all the rest, and the corner goes. Where two faces meet along two edges
//! (a flat cut on a cone's side) that has come out the other way round: the corner was left and
//! the rest was gone, a valid solid that no check of its topology faults. What tells the two apart
//! is where they are, so this names points of the part that no chamfer of the asked size gets to.
//!
//! # The reach
//!
//! In the plane square to the edge, what a chamfer takes off lies in the triangle of its two feet
//! and the point where the faces' tangent lines at the feet cross. Two of its sides are the
//! setbacks `d_1`, `d_2`, so no two points of it are further apart than `d_1 + d_2`. The edge is
//! itself in that triangle where a face is flat or bulges out, and off it by less than a side
//! where one is hollow: twice `d_1 + d_2` covers both.
//!
//! At an end of the edge the corner is cut by the faces there, not square. A face whose normal is
//! at an angle to the edge with cosine `c` is met by a section point `s` off the edge at most
//! `s sqrt(1 - c^2) / c` further along, `s / c` off the edge's end in all. The reach is divided by
//! the least such `c`. Below [`LEAST_END_COSINE`] the chamfer runs out along the face, and where it
//! ends is not bounded here: such a chamfer has no reach and is not checked. Nor has one at whose end
//! the same two faces meet along another edge that is not picked: a chamfer goes on along that one.
//! At an end where another picked edge starts, a face below the bound is left out: there the chamfer
//! goes on along that edge, within that edge's own reach.
//!
//! The setbacks are those asked and those that one pair of offsets, taken at any of the picked
//! edges' wedges, makes at any other ([`ChamferDefinition`]): a chamfer that keeps its offsets has
//! wider ones where the faces open or close.
//!
//! # The witnesses
//!
//! [`Witness`]es are the vertices, and the points at a quarter, a half and three quarters of each
//! edge, of the faces at the picked edges and of the faces at their ends, where they lie outside the
//! box of every picked edge grown by its reach. An end of a picked edge is always inside. The faces
//! further off are left out: a part that lost its far side lost its near faces' far sides first.

use crate::blend::chamfer_side::{outward, wedge_at};
use crate::blend::fillet_geom::p2::edges_apart_on_the_same_faces;
use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, PI};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::Brep;

/// The least cosine between a picked edge and the normal of a face at its end for which the
/// chamfer's end is bounded (module docs): about 84 degrees off square, ten times the reach.
const LEAST_END_COSINE: f64 = 0.1;

/// Where along an edge, as parts of its interval, its wedge is measured and its witnesses lie.
const PLACES: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// How far a chamfer of some edges can change the part (module docs).
#[derive(Debug, Clone)]
pub struct ChamferReach {
    /// Each picked edge's box, grown by its reach.
    boxes: Vec<Extent3d>,
}

/// A point of a part's boundary, and what of the part it lies on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Witness {
    /// The point.
    pub at: Point3,
    on: On,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum On {
    Vertex(VertexId),
    /// The edge, and the parameter on it.
    Edge(EdgeId, f64),
}

impl Witness {
    /// Whether what this point lies on in the part it was taken from is still in `b`, at the same
    /// place. `false` says nothing: an edge cut short may still run on past the point under
    /// another name.
    #[must_use]
    pub fn still_named(&self, k: &Kernel, b: &Brep) -> bool {
        let tol = b.tolerance();
        match self.on {
            On::Vertex(v) => b.vertex(v).is_ok_and(|v| v.point.distance(self.at) <= tol),
            On::Edge(e, t) => b.edge(e).is_ok_and(|e| {
                t >= e.interval.min()
                    && t <= e.interval.max()
                    && e.curve
                        .as_ref()
                        .and_then(|c| c.evaluate_point(k, t).ok())
                        .is_some_and(|p| p.distance(self.at) <= tol)
            }),
        }
    }
}

impl ChamferReach {
    /// The reach of the chamfer of `edges` by `sizes` (one for all, or one for each), or `None`
    /// where it is not bounded: an edge that is not between two faces, a size its wedge does not
    /// take, or an end that runs out along a face (module docs).
    ///
    /// `b` may get trim curves it lacks, as any evaluation on it does.
    ///
    /// # Errors
    ///
    /// Those of the topology reads and the evaluations.
    pub fn of(
        k: &Kernel,
        b: &mut Brep,
        edges: &[EdgeId],
        sizes: &[ChamferSize],
    ) -> Result<Option<Self>> {
        let mut wedges = Vec::with_capacity(edges.len());
        for &e in edges {
            let interval = b.edge(e)?.interval;
            let mut here = Vec::with_capacity(PLACES.len());
            for t in PLACES {
                // the setback rays' angle is the supplement of the outward normals'
                here.push(PI - wedge_at(k, b, e, interval.evaluate(t))?);
            }
            wedges.push(here);
        }
        let all: Vec<f64> = wedges.iter().flatten().copied().collect();
        let mut boxes = Vec::with_capacity(edges.len());
        for (i, (&e, here)) in edges.iter().zip(&wedges).enumerate() {
            let Some(&size) = sizes.get(i).or_else(|| sizes.first()) else {
                return Ok(None);
            };
            let Some(across) = widest_setbacks(size, &all, here) else {
                return Ok(None);
            };
            let Some(cosine) = least_end_cosine(k, b, e, edges)? else {
                return Ok(None);
            };
            let interval = b.edge(e)?.interval;
            let Some(curve) = b.edge(e)?.curve.as_ref() else {
                return Ok(None);
            };
            let mut grown = curve.calculate_tight_bounding_box(k, &interval)?;
            grown.expand_absolute(2.0 * across / cosine);
            boxes.push(grown);
        }
        Ok((!boxes.is_empty()).then_some(Self { boxes }))
    }

    /// Whether the chamfer may change the part at `p`, to within `tol`.
    #[must_use]
    pub fn holds(&self, p: Point3, tol: f64) -> bool {
        self.boxes.iter().any(|grown| grown.contains_point(p, tol))
    }

    /// The points of `b`, the part before its chamfer of `edges`, that the chamfer leaves where
    /// they are (module docs).
    ///
    /// # Errors
    ///
    /// Those of the topology reads and the evaluations.
    pub fn beyond(&self, k: &Kernel, b: &Brep, edges: &[EdgeId]) -> Result<Vec<Witness>> {
        let mut faces: Vec<FaceId> = Vec::new();
        for &e in edges {
            let (start, end) = edge::start_end_vertices(b, e)?;
            let mut near = edge::faces(b, e, None)?;
            for v in [start, end].into_iter().flatten() {
                near.extend(vertex::faces(b, v)?);
            }
            for f in near {
                if !faces.contains(&f) {
                    faces.push(f);
                }
            }
        }
        let tol = b.tolerance();
        let mut seen: std::collections::HashSet<EdgeId> = std::collections::HashSet::new();
        let mut corners: std::collections::HashSet<VertexId> = std::collections::HashSet::new();
        let mut out = Vec::new();
        for f in faces {
            for e in face4::edges(b, f, None, false, None)? {
                if !seen.insert(e) {
                    continue;
                }
                let (start, end) = edge::start_end_vertices(b, e)?;
                for v in [start, end].into_iter().flatten() {
                    let at = b.vertex(v)?.point;
                    if corners.insert(v) && !self.holds(at, tol) {
                        out.push(Witness {
                            at,
                            on: On::Vertex(v),
                        });
                    }
                }
                let found = b.edge(e)?;
                let Some(curve) = found.curve.as_ref() else {
                    continue;
                };
                for part in [0.25, 0.5, 0.75] {
                    let t = found.interval.evaluate(part);
                    let at = curve.evaluate_point(k, t)?;
                    if !self.holds(at, tol) {
                        out.push(Witness {
                            at,
                            on: On::Edge(e, t),
                        });
                    }
                }
            }
        }
        Ok(out)
    }
}

/// The most `d_1 + d_2` can be for a chamfer of `size` on an edge whose wedges are `here`, held at
/// every station or as the one pair of offsets of any wedge in `all`. `None` where a wedge does not
/// take the size.
fn widest_setbacks(size: ChamferSize, all: &[f64], here: &[f64]) -> Option<f64> {
    let mut most = 0.0_f64;
    for &w in here {
        let [a, b] = ChamferDefinition::new(size, w).ok()?.setbacks();
        most = most.max(a + b);
    }
    for &measured in all {
        let [r1, r2] = ChamferDefinition::new(size, measured)
            .ok()?
            .offsets()
            .ok()?;
        for &w in here {
            // the setbacks of these offsets at `w`, whatever their signs
            let (s, c) = det::sin_cos(w);
            most = most.max(((r2 + r1 * c) / s).abs() + ((r1 + r2 * c) / s).abs());
        }
    }
    (most.is_finite() && most > 0.0).then_some(most)
}

/// The least cosine between picked edge `e` and the normal of a face at one of its ends, not one of
/// its own two. `None` below [`LEAST_END_COSINE`], and where the two faces run on together past an
/// end. At an end that is another picked edge's too, neither: such a face is left out.
fn least_end_cosine(k: &Kernel, b: &mut Brep, e: EdgeId, picked: &[EdgeId]) -> Result<Option<f64>> {
    let own = edge::faces(b, e, None)?;
    let Some(along) = b.edge(e)?.edgeuses.first().copied() else {
        return Ok(None);
    };
    let interval = b.edge(e)?.interval;
    let (start, end) = edge::start_end_vertices(b, e)?;
    if start == end {
        return Ok(Some(1.0));
    }
    let mut least = 1.0_f64;
    for (v, t) in [(start, interval.min()), (end, interval.max())] {
        let Some(v) = v else {
            continue;
        };
        let at_end = vertex::edges(b, v, None)?;
        let goes_on = at_end.iter().any(|x| *x != e && picked.contains(x));
        let tangent = evaluate_binormal(k, b, along, t, false, &BinormalOptions::default())?
            .tangent
            .unitize()?;
        for x in at_end {
            if x == e {
                continue;
            }
            let beside = edge::faces(b, x, None)?;
            if own.len() == 2 && own.iter().all(|f| beside.contains(f)) {
                if goes_on {
                    continue;
                }
                return Ok(None);
            }
            let (x_start, _) = edge::start_end_vertices(b, x)?;
            let interval = b.edge(x)?.interval;
            let at = if x_start == Some(v) {
                interval.min()
            } else {
                interval.max()
            };
            for eu in b.edge(x)?.edgeuses.clone() {
                let Some(f) = eu1::face(b, eu)? else {
                    continue;
                };
                if own.contains(&f) {
                    continue;
                }
                let (_, normal) = outward(k, b, eu, at)?;
                let cosine = normal.dot(tangent).abs();
                if !(goes_on && cosine < LEAST_END_COSINE) {
                    least = least.min(cosine);
                }
            }
        }
    }
    Ok((least >= LEAST_END_COSINE).then_some(least))
}

/// A part cut in two between an edge and the other edges its two faces meet along ([`between_twins`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Between {
    /// The box that takes off the side without the edge, before `frame`: a corner and its lengths.
    pub corner: [f64; 3],
    /// See `corner`.
    pub lengths: [f64; 3],
    /// Where that box goes: the images of x, y and z, then of the origin.
    pub frame: [[f64; 4]; 4],
    /// The middle of the edge.
    pub middle: Point3,
    /// How near `middle` an edge of the cut part is, to be that edge.
    pub near: f64,
    /// The outward unit normal at the edge's middle of the face asked for.
    pub first: Vec3,
}

/// Two opposite corners of a box and the matrix that places it ([`far_box`]).
type FarBox = ([f64; 3], [f64; 3], [[f64; 4]; 4]);

/// The box from the flat through `origin`, square to the unit `away`, on the side `away` points to and
/// past every point within `span` of `origin`: its corner, lengths and frame ([`Between`]).
fn far_box(origin: Point3, away: Vec3, span: f64) -> Result<FarBox> {
    // the axis least along `away` is never parallel to it
    let [x, y, z] = [away.x.abs(), away.y.abs(), away.z.abs()];
    let aside = if x <= y && x <= z {
        Vec3::X
    } else if y <= z {
        Vec3::Y
    } else {
        Vec3::Z
    };
    // `away`, `side`, `up` are right-handed
    let up = away.cross(aside).unitize()?;
    let side = up.cross(away);
    let far = 2.0 * span;
    Ok((
        [0.0, -far, -far],
        [far, 2.0 * far, 2.0 * far],
        [
            [away.x, away.y, away.z, 0.0],
            [side.x, side.y, side.z, 0.0],
            [up.x, up.y, up.z, 0.0],
            [origin.x, origin.y, origin.z, 1.0],
        ],
    ))
}

/// The part cut by a flat with `e` on one side and every other edge the same two faces meet along on
/// the other: without what is past the flat, the two faces meet along `e` only. `first` is the one of
/// its faces whose normal is wanted. Both are clear of the flat by half as much again as the larger
/// setback of `size` at a right wedge: a contact is the distance asked from where the faces' tangents
/// cross, and the rest keeps it off the cut. `None` where there is no such other edge, or no
/// such flat square to the line between the edges' middles, by five points of each edge.
///
/// # Errors
///
/// Those of the topology reads and the evaluations.
pub fn between_twins(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    first: FaceId,
    size: ChamferSize,
) -> Result<Option<Between>> {
    let room = 1.5 * size.right_wedge_reach();
    let twins = edges_apart_on_the_same_faces(k, b, e)?;
    let places = |b: &Brep, e: EdgeId| -> Result<Vec<Point3>> {
        let found = b.edge(e)?;
        let Some(curve) = found.curve.as_ref() else {
            return Ok(Vec::new());
        };
        PLACES
            .iter()
            .map(|&t| curve.evaluate_point(k, found.interval.evaluate(t)))
            .collect()
    };
    let own = places(b, e)?;
    let mut others = Vec::new();
    for &twin in &twins {
        others.push(places(b, twin)?);
    }
    let Some(&middle) = own.get(PLACES.len() / 2) else {
        return Ok(None);
    };
    let nearest = others
        .iter()
        .filter_map(|p| p.get(PLACES.len() / 2).copied())
        .min_by(|p, q| p.distance(middle).total_cmp(&q.distance(middle)));
    let Some(nearest) = nearest.filter(|p| p.distance(middle) > 2.0 * room) else {
        return Ok(None);
    };
    let towards = (middle - nearest).unitize()?;
    let along = |p: &Point3| (*p - nearest).dot(towards);
    let near = own.iter().map(along).fold(f64::INFINITY, f64::min);
    let far = others
        .iter()
        .flatten()
        .map(along)
        .fold(f64::NEG_INFINITY, f64::max);
    if !(near.is_finite() && far.is_finite() && near - far >= 2.0 * room) {
        return Ok(None);
    }
    let t = b.edge(e)?.interval.evaluate(0.5);
    for eu in b.edge(e)?.edgeuses.clone() {
        if eu1::face(b, eu)? == Some(first) {
            let (_, normal) = outward(k, b, eu, t)?;
            let origin = nearest + towards * (0.5 * (near + far));
            let span = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
                .max_distance_to_point(origin);
            if !(span.is_finite() && span > 0.0) {
                return Ok(None);
            }
            let (corner, lengths, frame) = far_box(origin, towards * -1.0, span)?;
            return Ok(Some(Between {
                corner,
                lengths,
                frame,
                middle,
                near: 1e-3 * room,
                first: normal,
            }));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::create_box;

    /// The edge of `b` whose middle is `p`.
    fn edge_at(k: &Kernel, b: &Brep, p: Vec3) -> EdgeId {
        let on = |e: &EdgeId| {
            let e = b.edge(*e).unwrap();
            let c = e.curve.as_ref().unwrap();
            c.evaluate_point(k, e.interval.evaluate(0.5))
                .unwrap()
                .distance(p)
                < 1e-9
        };
        b.edge_list().iter().copied().find(on).unwrap()
    }

    /// A box 10 by 10 by 10, its top front edge chamfered 1 and 0.5. Between square faces the
    /// reach is 2 (1 + 0.5) = 3 about the edge, whose ends are in it. The box's other six corners
    /// are 10 off, so all are witnesses.
    #[test]
    fn the_far_edges_of_a_box_are_out_of_its_chamfers_reach() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let e = edge_at(&k, &b, Vec3::new(5.0, 0.0, 10.0));
        let sizes = [ChamferSize::Distances([1.0, 0.5])];
        let reach = ChamferReach::of(&k, &mut b, &[e], &sizes).unwrap().unwrap();
        assert!(reach.holds(Vec3::new(0.0, 2.9, 10.0), 0.0));
        assert!(!reach.holds(Vec3::new(0.0, 3.1, 10.0), 0.0));
        let beyond = reach.beyond(&k, &b, &[e]).unwrap();
        let corners = beyond
            .iter()
            .filter(|w| matches!(w.on, On::Vertex(_)))
            .count();
        assert_eq!(corners, 6);
        // of the other edges along x, two are on the picked edge's faces; the one across from it is
        // on none of the four faces at the picked edge and its ends
        for (y, z) in [(10.0, 10.0), (10.0, 0.0), (0.0, 0.0)] {
            let p = Vec3::new(5.0, y, z);
            assert!(
                beyond.iter().any(|w| w.at.distance(p) < 1e-9) == ((y, z) != (10.0, 0.0)),
                "{y} {z}"
            );
        }
        assert!(beyond.iter().all(|w| w.still_named(&k, &b)));
    }

    /// The box past the flat x = 3 from the edge's side at larger x: it starts at that flat, whichever
    /// way it is turned about it, and runs on to smaller x.
    #[test]
    fn the_far_box_starts_at_the_flat_and_leads_away_from_the_edge() {
        let (corner, lengths, frame) =
            far_box(Vec3::new(3.0, 1.0, 2.0), Vec3::new(-1.0, 0.0, 0.0), 5.0).unwrap();
        let at = |p: [f64; 3]| {
            let on = |j: usize| (0..3).map(|i| p[i] * frame[i][j]).sum::<f64>() + frame[3][j];
            [on(0), on(1), on(2)]
        };
        let end = [0, 1, 2].map(|i| corner[i] + lengths[i]);
        let (a, b) = (at(corner), at(end));
        assert!((a[0] - 3.0).abs() < 1e-12 && (b[0] + 7.0).abs() < 1e-12);
        for (j, middle) in [(1, 1.0), (2, 2.0)] {
            assert!((0.5 * (a[j] + b[j]) - middle).abs() < 1e-12);
            assert!(((a[j] - b[j]).abs() - 20.0).abs() < 1e-12);
        }
    }

    /// A box meets each pair of its faces along one edge only, so no flat parts it from a twin.
    #[test]
    fn a_boxs_edge_has_no_twin() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let e = edge_at(&k, &b, Vec3::new(5.0, 0.0, 10.0));
        let first = edge::faces(&b, e, None).unwrap()[0];
        let size = ChamferSize::Distances([1.0, 1.0]);
        let between = between_twins(&k, &mut b, e, first, size).unwrap();
        assert_eq!(between, None);
    }
}
