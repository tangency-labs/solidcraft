//! Entities picked by point: for an application that names the edges and vertices of an
//! operation by points near them (a click, a saved design's pick points) and needs the index
//! each point means before it calls the operation.
//!
//! - [`edges`]: per point, the body's edge nearest it.
//! - [`vertices`]: per point, the body's vertex nearest it.
//! - [`faces`]: per point, the body's face nearest it, as it is trimmed.
//! - [`Body::face_at`]: the face a point lies on, by the kernel's classification.
//! - [`Body::faces_on_one_surface`]: picks grown across the edges where the kernel proves one
//!   surface continues.
//! - [`stored_face`] and [`stored_edge`]: whether a saved record index and approximate hit
//!   still name that exact face or edge, without choosing a replacement entity.
//! - [`circle_centres_may_reach`]: whether a record's edge can have its circle's centre by a point,
//!   before its kernel body is made.
//! - [`chain_gap`]: where picked edges stop running on from one another, and the unpicked edges
//!   that join them across the gap.
//!
//! The rule is one for both. A point picks the entity nearest it. It picks none
//! ([`Miss::None`]) when that entity is farther than the tolerance asked. It is ambiguous
//! ([`Miss::Ambiguous`]) when the second nearest is within the tolerance too and farther than
//! the nearest by at most the body's own tolerance: two entities the body itself holds as one
//! place. The points are taken in order and the first that misses ends the pick.
//!
//! Every distance is the kernel's (`query::api_queries::edge_closest_point`,
//! `query::api_queries::vertex_distance`, `query::api_queries::face_closest_point_in_shape`);
//! ops compares them. An edge or face whose closest-point solve answers with a status (no point
//! found) is passed over, as one the point cannot be near.
//! Indices are the body's native lists', as [`crate::blend`] takes them; a copy keeps the order
//! ([`Body::copy`]).

use solidcore::query::api_queries as q;
use std::collections::BTreeMap;

use solidcore::error::EntityRef;
use solidcore::geom::object::Shape;
use solidcore::intersect::point_class::PointClassType;
use solidcore::query::brep::{BrepClassifier, BrepQuery, LiveBrepObjects};
use solidcore::query::faces_continue::{faces_continue, Continues};
use solidcore::topology::{edge, face, BrepId, EdgeId, FaceId};
use solidcore::{Brep, Kernel, Point3};
use solidcore_record::brep::{Brep as Record, Curve};

use crate::body::Body;
use crate::measure::box_max_distance_to_point;
use crate::order::{self, Order};
use crate::session::{answer, read_body, with_body, Answer};
use crate::{Error, Result};

/// The largest tolerance a pick takes.
pub const MAX_TOLERANCE: f64 = 1e6;

/// Why a pick chose no entity, and the index of the point that chose none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    /// The point is farther than the tolerance from every entity.
    None(usize),
    /// The point is equally near to two entities: both within the tolerance, their distances
    /// apart by at most the body's own tolerance.
    Ambiguous(usize),
}

/// What a pick chose: per point, the index of its entity in the body's native list, or the
/// first point that chose none.
pub type Picked = std::result::Result<Vec<usize>, Miss>;

impl Answer for Picked {}

/// The points as the kernel's, and the tolerance, checked.
pub(crate) fn checked(points: &[[f64; 3]], tolerance: f64) -> Result<Vec<Point3>> {
    let tolerance_ok = tolerance.is_finite() && tolerance > 0.0 && tolerance < MAX_TOLERANCE;
    let points_ok = points.iter().flatten().all(|x| x.is_finite());
    if !(tolerance_ok && points_ok) {
        return Err(Error::Argument);
    }
    Ok(points
        .iter()
        .map(|p| Point3::new(p[0], p[1], p[2]))
        .collect())
}

/// The rule of the module on the distances `distance` gives from each point to each of `count`
/// entities (`None`: an entity passed over).
fn nearest(
    count: usize,
    points: &[Point3],
    tolerance: f64,
    body_tolerance: f64,
    mut distance: impl FnMut(usize, Point3) -> solidcore::Result<Option<f64>>,
) -> solidcore::Result<Picked> {
    let mut picked = Vec::new();
    for (i, &p) in points.iter().enumerate() {
        let (mut best, mut d0, mut d1) = (None, f64::INFINITY, f64::INFINITY);
        for x in 0..count {
            let Some(d) = distance(x, p)? else { continue };
            if !d.is_finite() {
                continue;
            }
            if d < d0 {
                d1 = d0;
                d0 = d;
                best = Some(x);
            } else if d < d1 {
                d1 = d;
            }
        }
        let Some(best) = best.filter(|_| d0 <= tolerance) else {
            return Ok(Err(Miss::None(i)));
        };
        if d1 <= tolerance && apart(d0, d1) <= body_tolerance {
            return Ok(Err(Miss::Ambiguous(i)));
        }
        picked.push(best);
    }
    Ok(Ok(picked))
}

/// How much farther the second nearest entity is than the nearest.
#[allow(
    clippy::float_arithmetic,
    reason = "two of the kernel's distances compared with a tolerance, not a geometric quantity (docs/layers.md)"
)]
fn apart(nearest: f64, second: f64) -> f64 {
    second - nearest
}

/// Per point of `points`, the index in `body`'s native edge list of the edge nearest it within
/// `tolerance`, by the module's rule; the first point that picks no edge otherwise.
///
/// # Errors
/// [`Error::Argument`] for a coordinate that is not finite or a tolerance not finite, positive
/// and below [`MAX_TOLERANCE`]; the kernel's error from a closest-point solve that is no
/// status; [`Error::Internal`] for a body a panic left unfinished.
pub fn edges(body: &Body, points: &[[f64; 3]], tolerance: f64) -> Result<Picked> {
    let points = checked(points, tolerance)?;
    read_body("pick::edges", body, |k: &mut Kernel, b: &Brep| {
        edges_of(k, b, &points, tolerance)
    })
}

/// [`edges`] on a B-rep already in hand (an operation's, inside its call), the points checked
/// ([`checked`]).
pub(crate) fn edges_of(
    k: &mut Kernel,
    b: &Brep,
    points: &[Point3],
    tolerance: f64,
) -> solidcore::Result<Picked> {
    let list = b.edge_list();
    nearest(list.len(), points, tolerance, b.tolerance(), |x, p| {
        let Some(&e) = list.get(x) else {
            return Ok(None);
        };
        Ok(answer(q::edge_closest_point(k, b, e, p))?.map(|c| c.closest.distance))
    })
}

/// Per point of `points`, the index in `body`'s native vertex list of the vertex nearest it
/// within `tolerance`, by the module's rule; the first point that picks no vertex otherwise.
///
/// # Errors
/// [`Error::Argument`] for a coordinate that is not finite or a tolerance not finite, positive
/// and below [`MAX_TOLERANCE`]; the kernel's refusal of a distance that overflows;
/// [`Error::Internal`] for a body a panic left unfinished.
pub fn vertices(body: &Body, points: &[[f64; 3]], tolerance: f64) -> Result<Picked> {
    let points = checked(points, tolerance)?;
    read_body("pick::vertices", body, |_: &mut Kernel, b: &Brep| {
        let list = b.vertex_list();
        nearest(list.len(), &points, tolerance, b.tolerance(), |x, p| {
            let Some(&v) = list.get(x) else {
                return Ok(None);
            };
            Ok(Some(q::vertex_distance(b, v, p)?.value))
        })
    })
}

/// Per point of `points`, the index in `body`'s native face list of the face nearest it within
/// `tolerance`, by the module's rule: each face's distance as it is trimmed
/// (`SmApiFaceClosestPoint`), its shape made once for all the points. A face whose shape the
/// kernel cannot make is passed over, as is one whose solve answers with a status. The kernel's
/// solve may add UV trim curves to the body.
///
/// # Errors
/// [`Error::Argument`] for a coordinate that is not finite or a tolerance not finite, positive
/// and below [`MAX_TOLERANCE`]; the kernel's error from a closest-point solve that is no
/// status; [`Error::Internal`] for a body a panic left unfinished.
pub fn faces(body: &Body, points: &[[f64; 3]], tolerance: f64) -> Result<Picked> {
    let points = checked(points, tolerance)?;
    with_body("pick::faces", body, |k: &mut Kernel, b: &mut Brep| {
        let id = BrepId::from_index(0);
        let list = b.face_list().to_vec();
        let mut shapes = Vec::with_capacity(list.len());
        for &f in &list {
            shapes.push(answer(Shape::new(
                k,
                &(id, &*b),
                &[],
                &[(id, f)],
                &[],
                &[],
            ))?);
        }
        let body_tolerance = b.tolerance();
        let query = BrepQuery::of_brep(b);
        let identity = query.effective_identity();
        let objects = LiveBrepObjects::new(b, &identity, None)?;
        let k: &Kernel = k;
        nearest(list.len(), &points, tolerance, body_tolerance, |x, p| {
            let (Some(&f), Some(Some(shape))) = (list.get(x), shapes.get(x)) else {
                return Ok(None);
            };
            Ok(answer(q::face_closest_point_in_shape(
                k,
                shape,
                &objects,
                (id, f),
                p,
            ))?
            .map(|c| c.distance))
        })
    })
}

impl Answer for Vec<FaceId> {}

impl Body {
    /// The record face (through `order`) point `p` lies on, within `reach` of it, or `None`:
    /// the kernel's classification of the point against the body at that tolerance
    /// (`SmBrep::Point3DClassify`, with boundary intersections). A point the kernel puts on an
    /// edge or a vertex is on more than one face and picks none; so does a point off the body or
    /// one the kernel does not classify. Never a face guessed by nearness.
    ///
    /// # Errors
    /// [`Error::Argument`] for a coordinate or a reach that is not finite and positive; the
    /// kernel's status (its classification may add trim curves to the body).
    pub fn face_at(&self, order: &Order, p: [f64; 3], reach: f64) -> Result<Option<usize>> {
        if !(p.iter().all(|x| x.is_finite()) && reach.is_finite() && reach > 0.0) {
            return Err(Error::Argument);
        }
        let point = Point3::new(p[0], p[1], p[2]);
        let found = read_body("face_at", self, |k, b| {
            let mut classifier = BrepClassifier::of_brep(b);
            let pc = match classifier.point_3d_classify(k, point, reach, true) {
                Ok(pc) => pc,
                Err(e) if e.sm_status().is_some() => return Ok(None),
                Err(e) => return Err(e),
            };
            Ok(match (pc.point_class(), pc.object()) {
                (PointClassType::Face, Some(EntityRef::Face(f))) => Some(f),
                _ => None,
            })
        })?;
        Ok(found.and_then(|f| order.faces.iter().position(|&x| x == f)))
    }

    /// Record faces `faces` (through `order`) and every face joined to them, across an edge not
    /// in `keep_edges` (record edge indices: the edges that stay apart, such as a split face's
    /// line), where the kernel proves the two faces continue one surface with the same outward
    /// side ([`faces_continue`]). An edge the kernel leaves undecided is not crossed. The picks
    /// first, in their order, then each face as it is reached.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or the edges; the kernel's (a side it is
    /// unsure is material, a dangling id).
    pub fn faces_on_one_surface(
        &self,
        order: &Order,
        faces: &[usize],
        keep_edges: &[usize],
    ) -> Result<Vec<usize>> {
        let seeds: Vec<FaceId> = faces
            .iter()
            .map(|&i| order::face(order, i))
            .collect::<Result<_>>()?;
        let keep: Vec<EdgeId> = keep_edges
            .iter()
            .map(|&i| order::edge(order, i))
            .collect::<Result<_>>()?;
        let index: BTreeMap<FaceId, usize> = order
            .faces
            .iter()
            .enumerate()
            .map(|(i, &f)| (f, i))
            .collect();
        let grown = read_body("faces_on_one_surface", self, |_, b| {
            let mut out: Vec<FaceId> = Vec::new();
            for f in seeds {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
            let mut next = 0;
            while let Some(&f) = out.get(next) {
                next += 1;
                for e in face::edges(b, f, None, false, None)? {
                    if keep.contains(&e) {
                        continue;
                    }
                    for g in edge::faces(b, e, None)? {
                        if g != f
                            && !out.contains(&g)
                            && faces_continue(b, f, g, e)? == Continues::Proved
                        {
                            out.push(g);
                        }
                    }
                }
            }
            Ok(out)
        })?;
        grown
            .into_iter()
            .map(|f| index.get(&f).copied().ok_or(Error::Argument))
            .collect()
    }
}

/// The allowance of an approximate stored hit on the body [`Body::bounds`] boxes
/// ([`stored_allowance`]).
fn stored_tolerance(body: &Body, record_tolerance: f64) -> Result<f64> {
    let (lo, hi) = body.bounds()?;
    stored_allowance(lo, hi, record_tolerance)
}

/// Whether the centre of a circular edge of `record`, as [`Body::circle_edge_at`] reads it, may lie
/// within `reach` of one of `picks`: `false` only when none does. Read from the record, so asking
/// makes no kernel body. An edge labelled a circle is asked by its label's centre, whatever its
/// NURBS form is; and one on a rational spline by the kernel's
/// [`spline_circle_centre_may_reach`](solidcore::eval::circle::spline_circle_centre_may_reach),
/// a label its form does not prove being dropped when the body is made.
///
/// For a record placed by a rigid move not made yet, the picks are the point where the record is
/// (moved back) and the point itself.
#[must_use]
pub fn circle_centres_may_reach(record: &Record, picks: &[[f64; 3]], reach: f64) -> bool {
    let points: Vec<Point3> = picks
        .iter()
        .map(|&[x, y, z]| Point3::new(x, y, z))
        .collect();
    record.edges.iter().any(|e| {
        let labelled = match &e.curve {
            Curve::Circle { frame, .. } => picks
                .iter()
                .any(|&p| crate::affine::point_may_reach_box(frame.origin, frame.origin, p, reach)),
            _ => false,
        };
        labelled
            || match e.parameters() {
                Curve::RationalSpline { knots, homogeneous } => {
                    solidcore::eval::circle::spline_circle_centre_may_reach(
                        knots,
                        homogeneous,
                        &points,
                        reach,
                    )
                }
                _ => false,
            }
    })
}

/// The allowance of an approximate stored hit (a stored face or edge pick) on a body boxed
/// from `lo` to `hi` with tolerance `record_tolerance`: a thousandth of the box diagonal, at
/// least a thousandth of a unit and the tolerance. Measuring the farthest box corner from its
/// least corner gives the diagonal through an existing kernel query. What [`stored_face`] and
/// [`stored_edge`] allow, for a body another kernel holds and boxes.
///
/// # Errors
/// [`Error::Argument`] for a box corner or tolerance that is not finite, a tolerance below
/// zero, and an allowance that is not finite.
#[allow(
    clippy::float_arithmetic,
    reason = "scales the kernel's measured diagonal for a workflow tolerance, not a geometric quantity (docs/layers.md)"
)]
pub fn stored_allowance(lo: [f64; 3], hi: [f64; 3], record_tolerance: f64) -> Result<f64> {
    // `max` passes over a NaN, and the floors would hide a tolerance below zero: refused first.
    if !(record_tolerance.is_finite() && record_tolerance >= 0.0) {
        return Err(Error::Argument);
    }
    let diagonal = box_max_distance_to_point(lo, hi, lo)?;
    let tolerance = (diagonal * 1e-3).max(1e-3).max(record_tolerance);
    if !tolerance.is_finite() {
        return Err(Error::Argument);
    }
    Ok(tolerance)
}

/// Whether a stored face index and approximate hit still name that exact trimmed face.
/// The allowance is a thousandth of the exact body box diagonal, at least a thousandth
/// of a unit and the record's tolerance. The point must
/// lie on the named face's surface and within its own trims, as [`Body::point_on_face`]
/// decides. No nearest face or display mesh substitutes for the supplied index.
///
/// The record must be a B-rep; callers holding mesh bodies must reject them before this call.
///
/// # Errors
/// Those of [`Body::from_record`], [`Body::bounds`] and [`Body::point_on_face`];
/// [`Error::Argument`] for an allowance that is not finite.
pub fn stored_face(record: &Record, face: usize, point: [f64; 3]) -> Result<bool> {
    let (body, order) = Body::from_record(record, true)?;
    let tolerance = stored_tolerance(&body, record.tolerance)?;
    Ok(body
        .point_on_face(&order, face, point, tolerance)?
        .is_some())
}

/// Whether a stored edge index and approximate hit still name that exact trimmed curve.
/// The allowance is a thousandth of the exact body box diagonal, at least a thousandth
/// of a unit and the record's tolerance. The named
/// edge's closest-point distance must be within it. No nearest edge or display mesh
/// substitutes for the supplied index.
///
/// The record must be a B-rep; callers holding mesh bodies must reject them before this call.
///
/// # Errors
/// Those of [`Body::from_record`], [`Body::bounds`] and [`Body::edge_closest_point`];
/// [`Error::Argument`] for an allowance that is not finite.
pub fn stored_edge(record: &Record, edge: usize, point: [f64; 3]) -> Result<bool> {
    let (body, order) = Body::from_record(record, true)?;
    let tolerance = stored_tolerance(&body, record.tolerance)?;
    Ok(body
        .edge_closest_point(&order, edge, point)?
        .is_some_and(|p| p.distance <= tolerance))
}

/// What a pick for the end of an extrusion stands for, made on or near an edge between faces
/// ([`edge_end`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeEnd {
    /// Not an edge pick: the face the pick lies on stands.
    NotEdge,
    /// The one face at the edge that can end the extrusion, by its index in the record.
    Face(usize),
    /// An edge between faces that can all end it but do not meet smoothly there (a ridge, a
    /// valley or two cones of different slope): no face to choose, so the pick's own level
    /// stands.
    Both,
}

impl Answer for EdgeEnd {}

/// Whether a distance is within `slack` of the nearest one: the same place.
#[allow(
    clippy::float_arithmetic,
    reason = "two of the kernel's distances compared with a tolerance, not a geometric quantity (docs/layers.md)"
)]
fn as_near(distance: f64, nearest: f64, slack: f64) -> bool {
    distance <= nearest + slack
}

/// Whether a distance is less than four times the nearest one: not clearly farther.
#[allow(
    clippy::float_arithmetic,
    reason = "two of the kernel's distances compared, not a geometric quantity (docs/layers.md)"
)]
fn not_clearly_farther(distance: f64, nearest: f64) -> bool {
    distance < 4.0 * nearest
}

/// How far apart two distances may be and still name one place: the record's tolerance and a
/// ten-millionth of the body's exact box diagonal.
#[allow(
    clippy::float_arithmetic,
    reason = "scales the kernel's measured diagonal for a workflow tolerance, not a geometric quantity (docs/layers.md)"
)]
fn same_place_slack(body: &Body, record_tolerance: f64) -> Result<f64> {
    let (lo, hi) = body.bounds()?;
    let diagonal = box_max_distance_to_point(lo, hi, lo)?;
    let slack = record_tolerance.max(1e-9) + 1e-7 * diagonal;
    if !slack.is_finite() {
        return Err(Error::Argument);
    }
    Ok(slack)
}

/// The faces an edge of the record lies between.
fn faces_of(record: &Record, edge: usize) -> std::collections::BTreeSet<usize> {
    record
        .edges
        .get(edge)
        .map(|e| e.uses.iter().map(|u| u.face as usize).collect())
        .unwrap_or_default()
}

/// A periodic face's own seam: an edge all of whose two or more uses are on one face.
fn seam(record: &Record, edge: usize) -> bool {
    record.edges.get(edge).is_some_and(|e| {
        e.uses.len() >= 2
            && e.uses
                .iter()
                .all(|u| e.uses.first().is_some_and(|f| f.face == u.face))
    })
}

/// A face's surface, given by value for the kernel's measures; `None` for one the conversion
/// refuses.
fn surface_of(record: &Record, face: usize) -> Option<solidcore::eval::Surface> {
    record
        .faces
        .get(face)
        .and_then(|f| solidcore_convert::surface(&f.surface).ok())
}

/// What a pick `point` for the end of an extrusion along `direction` stands for when it lies on
/// or near an edge of `record`: the edge nearest it by the kernel's exact closest-point solve
/// (`SmApiEdgeClosestPoint`; a periodic face's own seam is no edge between faces), within
/// `tolerance` and clearly nearer than any edge between other faces (one less than four times
/// as far says the pick is none of them). Edges as near as that one, to the record's
/// tolerance and a ten-millionth of the body's size, are the same pick (a vertex: all its
/// edges), their faces together. Of the faces there, one the extrusion does not run along
/// ([`solidcore::eval::sweep_along::runs_along`]) ends it ([`EdgeEnd::Face`]); several, of any
/// surface kind, that do not all meet smoothly at the picked edges
/// ([`crate::tangent::edges_smooth_ordered`] at
/// [`solidcore::eval::sweep_along::SMOOTH_ANGLE`]) are [`EdgeEnd::Both`];
/// otherwise the pick is [`EdgeEnd::NotEdge`].
///
/// The record must be a B-rep; callers holding mesh bodies must reject them before this call.
///
/// # Errors
/// [`Error::Argument`] for a coordinate that is not finite, a direction of no length or a
/// tolerance not finite, positive and below [`MAX_TOLERANCE`]; those of [`Body::from_record`],
/// [`Body::bounds`] and [`Body::edge_closest_point`].
pub fn edge_end(
    record: &Record,
    point: [f64; 3],
    direction: [f64; 3],
    tolerance: f64,
) -> Result<EdgeEnd> {
    checked(&[point, direction], tolerance)?;
    let direction = crate::measure::unit_direction(direction).ok_or(Error::Argument)?;
    let runs_along = |face: usize| -> Result<bool> {
        match surface_of(record, face) {
            Some(s) => {
                solidcore::eval::sweep_along::runs_along(&s, direction).ok_or(Error::Argument)
            }
            None => Ok(false),
        }
    };
    let (body, order) = Body::from_record(record, true)?;
    let mut distances = Vec::with_capacity(record.edges.len());
    for e in 0..record.edges.len() {
        if seam(record, e) {
            continue;
        }
        if let Some(c) = body.edge_closest_point(&order, e, point)? {
            if c.distance.is_finite() {
                distances.push((e, c.distance));
            }
        }
    }
    let Some(&(nearest, d)) = distances.iter().min_by(|a, b| a.1.total_cmp(&b.1)) else {
        return Ok(EdgeEnd::NotEdge);
    };
    if d > tolerance {
        return Ok(EdgeEnd::NotEdge);
    }
    let slack = same_place_slack(&body, record.tolerance)?;
    let mut at = faces_of(record, nearest);
    let mut picked = vec![nearest];
    for &(other, dist) in &distances {
        if other == nearest {
            continue;
        }
        if as_near(dist, d, slack) {
            at.extend(faces_of(record, other));
            picked.push(other);
        } else if not_clearly_farther(dist, d) && !faces_of(record, other).is_subset(&at) {
            return Ok(EdgeEnd::NotEdge);
        }
    }
    let mut ends = std::collections::BTreeSet::new();
    for &f in &at {
        if !runs_along(f)? {
            ends.insert(f);
        }
    }
    if ends.len() == 1 {
        return Ok(ends
            .first()
            .map_or(EdgeEnd::NotEdge, |&only| EdgeEnd::Face(only)));
    }
    if ends.is_empty() {
        return Ok(EdgeEnd::NotEdge);
    }
    // Faces that meet smoothly at the picked edges are one surface; any two that do not (a
    // ridge, a valley, two cones of different slope), or that meet at no picked edge, leave no
    // face to choose.
    let between: Vec<usize> = picked
        .into_iter()
        .filter(|&e| faces_of(record, e).is_subset(&ends))
        .collect();
    let joined: std::collections::BTreeSet<usize> =
        between.iter().flat_map(|&e| faces_of(record, e)).collect();
    let smooth = joined == ends
        && crate::tangent::edges_smooth_ordered(
            &body,
            &order,
            &between,
            solidcore::eval::sweep_along::SMOOTH_ANGLE,
        )?
        .into_iter()
        .all(|s| s == Some(true));
    Ok(if smooth {
        EdgeEnd::NotEdge
    } else {
        EdgeEnd::Both
    })
}

/// Where a pick of edges that do not run on from one another breaks ([`chain_gap`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ChainGap {
    /// Which of the run's two ends the gap is at: 0 its start, 1 its end.
    pub end: usize,
    /// The left-over picked edge (its record index) whose vertex is nearest that end.
    pub edge: usize,
    /// How far apart the two vertices are, in mm.
    pub distance: f64,
    /// Unpicked edges of the record that join the two vertices without leaving the gap (every
    /// vertex on the way within `distance` of one of them), fewest first, in order from the run's
    /// end; empty when none does.
    pub between: Vec<usize>,
}

/// Where a pick of `record`'s edges stops running on: of a run of picked edges that do run on
/// from one another, ending at vertices `ends` (its start and its end), and the picked edges
/// `rest` it does not reach, the run end and left-over edge whose vertices are nearest, and the
/// edges of the record not in `picked` that join those two vertices inside the gap
/// ([`ChainGap::between`]): the edges a pick has to add to run on. `None` when `rest` is empty.
///
/// # Errors
/// [`Error::Argument`] for a vertex or edge index outside the record or a coordinate that is
/// not finite; the kernel's refusal of a distance.
pub fn chain_gap(
    record: &Record,
    ends: [u32; 2],
    rest: &[usize],
    picked: &[usize],
) -> Result<Option<ChainGap>> {
    let point = |v: u32| -> Result<[f64; 3]> {
        record
            .vertices
            .get(v as usize)
            .map(|x| x.point)
            .ok_or(Error::Argument)
    };
    let mut best: Option<(usize, usize, u32, f64)> = None;
    for (end, &from) in ends.iter().enumerate() {
        for &edge in rest {
            let e = record.edges.get(edge).ok_or(Error::Argument)?;
            for &to in &e.vertices {
                let d = crate::measure::point_distance(point(from)?, point(to)?)?.value;
                if best.is_none_or(|b| d < b.3) {
                    best = Some((end, edge, to, d));
                }
            }
        }
    }
    let Some((end, edge, to, distance)) = best else {
        return Ok(None);
    };
    let from = ends.get(end).copied().ok_or(Error::Argument)?;
    let (a, b) = (point(from)?, point(to)?);
    let inside = |v: u32| -> Result<bool> {
        let p = point(v)?;
        Ok(crate::measure::point_distance(a, p)?.value <= distance
            || crate::measure::point_distance(b, p)?.value <= distance)
    };
    // Fewest edges first: a breadth-first walk from the run's end over unpicked edges, through
    // vertices inside the gap, to the left-over edge's vertex. The unpicked edges at each vertex
    // are listed once, so the walk reads each edge at most twice however many vertices the gap
    // holds.
    let picked: std::collections::BTreeSet<usize> = picked.iter().copied().collect();
    let mut at_vertex: BTreeMap<u32, Vec<(usize, u32)>> = BTreeMap::new();
    for (k, e) in record.edges.iter().enumerate() {
        let [p, q] = e.vertices;
        if p == q || picked.contains(&k) {
            continue;
        }
        at_vertex.entry(p).or_default().push((k, q));
        at_vertex.entry(q).or_default().push((k, p));
    }
    let mut came: BTreeMap<u32, Option<(u32, usize)>> = BTreeMap::new();
    came.insert(from, None);
    let mut front = vec![from];
    while !front.is_empty() && !came.contains_key(&to) {
        let mut next = Vec::new();
        for &v in &front {
            for &(k, w) in at_vertex.get(&v).map_or(&[][..], Vec::as_slice) {
                if came.contains_key(&w) || !inside(w)? {
                    continue;
                }
                came.insert(w, Some((v, k)));
                next.push(w);
            }
        }
        front = next;
    }
    let mut between = Vec::new();
    if came.contains_key(&to) {
        let mut at = to;
        while let Some(Some((v, k))) = came.get(&at) {
            between.insert(0, *k);
            at = *v;
        }
    }
    Ok(Some(ChainGap {
        end,
        edge,
        distance,
        between,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{make_box, make_cylinder};

    /// The rule on plain numbers: entities at 0, 1 and 3 on a line, the points' x their place.
    #[test]
    fn the_nearest_within_tolerance_is_picked_unless_two_are_equally_near() {
        let at = [0.0f64, 1.0, 3.0];
        let d = |x: usize, p: Point3| Ok(Some((at[x] - p.x).abs()));
        let pts =
            |xs: &[f64]| -> Vec<Point3> { xs.iter().map(|&x| Point3::new(x, 0.0, 0.0)).collect() };
        assert_eq!(nearest(3, &pts(&[0.9]), 0.5, 1e-6, d).unwrap(), Ok(vec![1]));
        assert_eq!(
            nearest(3, &pts(&[2.0]), 0.5, 1e-6, d).unwrap(),
            Err(Miss::None(0))
        );
        // half way between 0 and 1, both within 1: ambiguous, at the second point
        assert_eq!(
            nearest(3, &pts(&[1.0, 0.5]), 1.0, 1e-6, d).unwrap(),
            Err(Miss::Ambiguous(1))
        );
        // each point has its own answer: the same entity twice is given twice
        assert_eq!(
            nearest(3, &pts(&[3.1, 2.9]), 0.5, 1e-6, d).unwrap(),
            Ok(vec![2, 2])
        );
        // an entity passed over is never the nearest
        let skip = |x: usize, p: Point3| Ok((x != 1).then(|| (at[x] - p.x).abs()));
        assert_eq!(
            nearest(3, &pts(&[0.9]), 0.5, 1e-6, skip).unwrap(),
            Err(Miss::None(0))
        );
        // a distance whose solve answers with a kernel status passes its entity over (the
        // capi skips any status other than success); any other kernel error fails the pick
        let failing = |e: fn() -> solidcore::SolidError| {
            move |x: usize, p: Point3| {
                answer(if x == 0 {
                    Err(e())
                } else {
                    Ok((at[x] - p.x).abs())
                })
            }
        };
        let status = || {
            solidcore::error::Failure::new(
                "test::q",
                solidcore::error::boolean::BooleanFailure::TreeBooleanFailed,
            )
            .into_error()
        };
        assert_eq!(
            nearest(3, &pts(&[0.1]), 1.0, 1e-6, failing(status)).unwrap(),
            Ok(vec![1])
        );
        let invalid = || solidcore::SolidError::invalid_input("test::q", "owner");
        assert!(matches!(
            nearest(3, &pts(&[0.1]), 1.0, 1e-6, failing(invalid)),
            Err(solidcore::SolidError::InvalidInput { .. })
        ));
        let unported = || solidcore::SolidError::unported("Sm::X", "u");
        assert!(matches!(
            nearest(3, &pts(&[0.1]), 1.0, 1e-6, failing(unported)),
            Err(solidcore::SolidError::Unported { .. })
        ));
    }

    /// On a 10 x 20 x 30 box: an edge's middle picks that edge (its closest point is the point,
    /// distance 0, and its two end vertices are the box's corners at x 0 and 10); a corner is
    /// equally near its three edges; a point 5 away from everything picks none at tolerance 1.
    #[test]
    fn a_box_s_edges_and_vertices_are_picked_by_point() {
        let b = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
        let [_, n_edges, n_vertices] = b.counts().unwrap();
        assert_eq!((n_edges, n_vertices), (12, 8));
        let middle = [5.0, 0.0, 0.0];
        let picked = edges(&b, &[middle, middle], 0.1).unwrap().unwrap();
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0], picked[1]);
        assert!(picked[0] < n_edges);
        // every edge's middle picks a different edge
        let middles = [
            [5.0, 0.0, 0.0],
            [5.0, 20.0, 0.0],
            [5.0, 0.0, 30.0],
            [5.0, 20.0, 30.0],
            [0.0, 10.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 30.0],
            [10.0, 10.0, 30.0],
            [0.0, 0.0, 15.0],
            [10.0, 0.0, 15.0],
            [0.0, 20.0, 15.0],
            [10.0, 20.0, 15.0],
        ];
        let mut all = edges(&b, &middles, 0.1).unwrap().unwrap();
        all.sort_unstable();
        assert_eq!(all, (0..12).collect::<Vec<_>>());
        assert_eq!(
            edges(&b, &[middle, [10.0, 20.0, 30.0]], 0.1).unwrap(),
            Err(Miss::Ambiguous(1))
        );
        assert_eq!(
            edges(&b, &[[5.0, -5.0, 0.0]], 1.0).unwrap(),
            Err(Miss::None(0))
        );
        // the same point picks its edge at a tolerance that reaches it
        assert_eq!(
            edges(&b, &[[5.0, -5.0, 0.0]], 6.0).unwrap(),
            Ok(vec![picked[0]])
        );

        let corner = vertices(&b, &[[10.0, 20.0, 30.0], [0.0, 0.0, 0.0]], 0.1)
            .unwrap()
            .unwrap();
        assert_ne!(corner[0], corner[1]);
        assert!(corner.iter().all(|&v| v < n_vertices));
        // half way along an edge 10 long, its two ends are 5 away each: ambiguous at 6, none at 1
        assert_eq!(
            vertices(&b, &[middle], 6.0).unwrap(),
            Err(Miss::Ambiguous(0))
        );
        assert_eq!(vertices(&b, &[middle], 1.0).unwrap(), Err(Miss::None(0)));
        // no points pick nothing
        assert_eq!(edges(&b, &[], 0.1).unwrap(), Ok(Vec::new()));
    }

    /// The 3 x 4 x 12 box has diagonal 13, so saved hits may be 0.013 away. Its bottom
    /// face and bottom front edge accept a 0.01 offset, refuse 0.02 and never substitute a
    /// different face or edge. A point on their untrimmed support beyond the box is refused.
    #[test]
    fn stored_hits_validate_the_named_trimmed_entity_with_exact_scale() {
        let body = make_box([0.0; 3], [3.0, 4.0, 12.0]).unwrap();
        let (record, order) = body.to_record().unwrap();
        assert_eq!(
            stored_tolerance(&body, record.tolerance).unwrap(),
            13.0 * 1e-3
        );
        let face_point = [1.5, 2.0, 0.0];
        let face = (0..record.faces.len())
            .find(|&face| {
                body.point_on_face(&order, face, face_point, 1e-6)
                    .unwrap()
                    .is_some()
            })
            .unwrap();
        assert!(stored_face(&record, face, face_point).unwrap());
        assert!(stored_face(&record, face, [1.5, 2.0, 0.01]).unwrap());
        assert!(!stored_face(&record, face, [1.5, 2.0, 0.02]).unwrap());
        assert!(!stored_face(&record, face, [4.0, 2.0, 0.0]).unwrap());
        assert!((0..record.faces.len())
            .filter(|&other| other != face)
            .all(|other| !stored_face(&record, other, face_point).unwrap()));

        let edge_point = [1.5, 0.0, 0.0];
        let edge = (0..record.edges.len())
            .find(|&edge| {
                body.edge_closest_point(&order, edge, edge_point)
                    .unwrap()
                    .is_some_and(|p| p.distance < 1e-6)
            })
            .unwrap();
        assert!(stored_edge(&record, edge, edge_point).unwrap());
        assert!(stored_edge(&record, edge, [1.5, 0.01, 0.0]).unwrap());
        assert!(!stored_edge(&record, edge, [1.5, 0.02, 0.0]).unwrap());
        assert!(!stored_edge(&record, edge, [4.0, 0.0, 0.0]).unwrap());
        assert!((0..record.edges.len())
            .filter(|&other| other != edge)
            .all(|other| !stored_edge(&record, other, edge_point).unwrap()));
        assert_eq!(
            stored_face(&record, record.faces.len(), face_point),
            Err(Error::Argument)
        );
        assert_eq!(
            stored_edge(&record, record.edges.len(), edge_point),
            Err(Error::Argument)
        );
        assert_eq!(
            stored_face(&record, face, [f64::NAN, 0.0, 0.0]),
            Err(Error::Argument)
        );
        assert_eq!(
            stored_edge(&record, edge, [0.0, f64::INFINITY, 0.0]),
            Err(Error::Argument)
        );
    }

    #[test]
    fn stored_hit_allowance_keeps_absolute_and_record_tolerance_floors() {
        let body = make_box([0.0; 3], [0.1; 3]).unwrap();
        assert_eq!(stored_tolerance(&body, 1e-6).unwrap(), 1e-3);
        assert_eq!(stored_tolerance(&body, 0.02).unwrap(), 0.02);
        assert_eq!(stored_tolerance(&body, f64::INFINITY), Err(Error::Argument));
        // The same allowance from a box alone, as a body another kernel holds gives it.
        assert_eq!(stored_allowance([0.0; 3], [0.1; 3], 1e-6).unwrap(), 1e-3);
        assert!(
            (stored_allowance([0.0; 3], [3000.0, 4000.0, 0.0], 1e-6).unwrap() - 5.0).abs() < 1e-12
        );
        assert_eq!(
            stored_allowance([0.0; 3], [f64::NAN, 0.0, 0.0], 1e-6),
            Err(Error::Argument)
        );
        for tolerance in [f64::NAN, f64::NEG_INFINITY, f64::INFINITY, -1e-3] {
            assert_eq!(
                stored_allowance([0.0; 3], [3.0, 4.0, 12.0], tolerance),
                Err(Error::Argument),
                "{tolerance}"
            );
        }
    }

    #[test]
    fn hostile_picks_are_refused() {
        let b = make_box([0.0; 3], [1.0; 3]).unwrap();
        for t in [0.0, -1.0, f64::NAN, f64::INFINITY, MAX_TOLERANCE] {
            assert_eq!(edges(&b, &[[0.0; 3]], t), Err(Error::Argument), "{t}");
            assert_eq!(vertices(&b, &[[0.0; 3]], t), Err(Error::Argument), "{t}");
        }
        assert_eq!(
            edges(&b, &[[f64::NAN, 0.0, 0.0]], 0.1),
            Err(Error::Argument)
        );
        assert_eq!(
            vertices(&b, &[[0.0, f64::INFINITY, 0.0]], 0.1),
            Err(Error::Argument)
        );
    }

    /// On a cylinder r 5 about z (z 0 to 10), a pick on its top rim at [0, 5, 10]: swept along z
    /// the cylinder is run along, so the top ends the sweep; slanted along [0, 1, 1] neither is,
    /// and a plane and a cylinder meeting square at the rim leave no face to choose, as two
    /// planes at an angle do (it was no edge pick when only flat faces could be both).
    #[test]
    fn an_edge_pick_between_a_plane_and_a_curved_face_at_an_angle_is_both() {
        let body = make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
        let (record, order) = body.to_record().unwrap();
        let top = (0..record.faces.len())
            .find(|&f| {
                body.point_on_face(&order, f, [0.0, 0.0, 10.0], 1e-6)
                    .unwrap()
                    .is_some()
            })
            .unwrap();
        let rim = [0.0, 5.0, 10.0];
        assert_eq!(
            edge_end(&record, rim, [0.0, 0.0, 1.0], 1.0).unwrap(),
            EdgeEnd::Face(top)
        );
        assert_eq!(
            edge_end(&record, rim, [0.0, 1.0, 1.0], 1.0).unwrap(),
            EdgeEnd::Both
        );
    }

    /// On a 10 x 20 x 30 box swept along z: a pick on a top edge (between the top and a side the
    /// sweep runs along) and one on a top corner take the top face, the one face there that ends
    /// the sweep; along x both faces at the edge are run along, so it is no edge pick; slanted,
    /// neither is, and the two square planes meet at an angle. A pick on the top's middle is
    /// farther than the tolerance from every edge, and one half way between two edges is none of
    /// them.
    #[test]
    fn an_edge_pick_for_an_extrusion_takes_the_face_that_ends_it() {
        let body = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
        let (record, order) = body.to_record().unwrap();
        let top_point = [5.0, 10.0, 30.0];
        let top = (0..record.faces.len())
            .find(|&f| {
                body.point_on_face(&order, f, top_point, 1e-6)
                    .unwrap()
                    .is_some()
            })
            .unwrap();
        let z = [0.0, 0.0, 1.0];
        assert_eq!(
            edge_end(&record, [5.0, 0.0, 30.0], z, 1.0).unwrap(),
            EdgeEnd::Face(top)
        );
        assert_eq!(
            edge_end(&record, [5.0, 0.01, 29.99], z, 1.0).unwrap(),
            EdgeEnd::Face(top)
        );
        assert_eq!(
            edge_end(&record, [0.0, 0.0, 30.0], z, 1.0).unwrap(),
            EdgeEnd::Face(top)
        );
        assert_eq!(
            edge_end(&record, [5.0, 0.0, 30.0], [1.0, 0.0, 0.0], 1.0).unwrap(),
            EdgeEnd::NotEdge
        );
        assert_eq!(
            edge_end(&record, [5.0, 0.0, 30.0], [0.0, 1.0, 1.0], 1.0).unwrap(),
            EdgeEnd::Both
        );
        assert_eq!(
            edge_end(&record, top_point, z, 1.0).unwrap(),
            EdgeEnd::NotEdge
        );
        // 5 from the edges at x 0 and 10, 10 from those at y 0 and 20: not clearly nearer
        assert_eq!(
            edge_end(&record, top_point, z, 6.0).unwrap(),
            EdgeEnd::NotEdge
        );
        assert_eq!(
            edge_end(&record, [5.0, 0.0, 30.0], [0.0; 3], 1.0),
            Err(Error::Argument)
        );
        assert_eq!(
            edge_end(&record, [5.0, f64::NAN, 30.0], z, 1.0),
            Err(Error::Argument)
        );
        assert_eq!(
            edge_end(&record, [5.0, 0.0, 30.0], z, 0.0),
            Err(Error::Argument)
        );
    }
}
