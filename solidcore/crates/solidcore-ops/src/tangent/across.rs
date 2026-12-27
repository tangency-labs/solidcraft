//! A curve on a face offset along the surface on across smooth edges (#34046), and the chain of
//! edges such an offset runs from.
//!
//! Not upstream; solidcore-native.
//!
//! **The region.** The face, then every face joined to it across a smooth edge (its two faces
//! meeting within the caller's `angle` all along it, the kernel's exact test), and so on: the walk
//! of [`super::tangent_face_chain_ordered`]. On it the surface runs on with one tangent plane
//! across every joining edge, so a geodesic reaching such an edge goes on along the next face
//! from the same point in the same direction.
//!
//! It is walked once for all that is asked on it ([`SmoothFaces`]): deciding which edges are smooth
//! costs far more than a geodesic does, and an offset cut where geodesics leave asks hundreds of
//! times.
//!
//! **The offset** ([`offset_across_faces`]): the kernel's
//! `solidcore::curve::geodesic_across::geodesic_offset_across` over the region's faces, each
//! joined to those across its smooth edges, read against the caller's trims (`on_face`): the
//! single-face offset's construction with each geodesic carried on across a smooth edge from the
//! point where it reaches it, in the same direction, for the length left. A geodesic that runs
//! over a trim or reaches a crease or the region's edge leaves (the single-face offset's word),
//! so a caller that keeps the runs of the curve whose geodesics stay keeps them here too.
//!
//! **The chain** ([`boundary_chain`]): the picked edge of the face, then at each end vertex the
//! one edge there that bounds another face of the region than the edge before (along one face the
//! source stays the edge picked, as an offset on one face takes it), is not a smooth edge between
//! two of its faces (the region's inside), and leaves the vertex within `angle` of the way the
//! edge before arrives
//! (`query::edge_turn::turn_at`), and so on. Where no edge or more than one does, the chain stops
//! and that vertex's point is given; a chain that comes back to its first edge is closed and
//! stops nowhere.
//!
//! Measured, not proved: as the single-face offset.

use std::collections::BTreeMap;

use solidcore::curve::from_parameters::{from_parameters, record_of};
use solidcore::curve::geodesic_across::{
    geodesic_ends_across, geodesic_offset_across, geodesics_stay_across,
};
use solidcore::curve::geodesic_offset::Side;
use solidcore::query::edge_turn::turn_at;
use solidcore::query::tangent_edge::Tangency;
use solidcore::topology::{edge, vertex};
use solidcore::{Brep, EdgeId, FaceId, Kernel, Point3, SolidError};
use solidcore_record::brep::{check_curve, check_interval, Budget, Curve, Invalid};

use super::{angle_ok, face_walk, index_of, Smooth};
use crate::curve::{OffsetMeasure, OffsetSide};
use crate::session::{read_body, with_body};
use crate::sweep::coord_ok;
use crate::{Body, Error, Order, Result};

pub use solidcore::curve::geodesic_across::{LEG_SAMPLES, MAX_LEGS};

/// Where a chain of pieces (each its two end points, in any order) stops: the ends that no other
/// end meets within `tolerance` (`solidcore::curve::geodesic_across::chain_stops`).
#[must_use]
pub fn chain_stops(pieces: &[[[f64; 3]; 2]], tolerance: f64) -> Vec<[f64; 3]> {
    let pieces: Vec<[Point3; 2]> = pieces
        .iter()
        .map(|[a, b]| [Point3::from(*a), Point3::from(*b)])
        .collect();
    solidcore::curve::geodesic_across::chain_stops(&pieces, tolerance)
        .into_iter()
        .map(Point3::to_array)
        .collect()
}

/// One edge of a [`BoundaryChain`] and the face of the region it bounds, record indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChainPiece {
    /// The edge.
    pub edge: usize,
    /// The face of the region it bounds (the offset goes into it).
    pub face: usize,
}

/// What [`boundary_chain`] answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoundaryChain {
    /// The edges in order along the chain, the picked one among them.
    pub pieces: Vec<ChainPiece>,
    /// The points of the vertices where the chain stops (none for a closed chain).
    pub stops: Vec<[f64; 3]>,
}

/// Where the geodesic of one station of an [`AcrossOffset`] ends
/// (`solidcore::curve::geodesic_across::StationEnd`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StationEnd {
    /// The station's parameter on the offset, the kernel's form of the curve's
    /// ([`crate::curve::offset_source_parameter`]).
    pub t: f64,
    /// The geodesic's end.
    pub point: [f64; 3],
    /// The face whose surface it ended on, a record index. The curve's own face's trims are not
    /// read: an end on that one may lie past them.
    pub face: usize,
}

/// A curve offset along a face and on across smooth edges ([`offset_across_faces`]).
#[derive(Clone, Debug, PartialEq)]
pub struct AcrossOffset {
    /// The offset: a cubic spline on the curve's own parameters through the stations' ends.
    pub curve: Curve,
    /// The largest distance found, at the middle of each span, between the offset and the end
    /// of the geodesic shot there: measured, not proved.
    pub deviation: f64,
    /// The end of every geodesic shot for it, in the order of the parameter.
    pub ends: Vec<StationEnd>,
    /// Some station's geodesic went on across a smooth edge onto another face.
    pub crossed: bool,
}

/// A face and those joined to it across smooth edges (the region of the module notes), read from the
/// body once for every offset asked on them.
#[derive(Debug)]
pub struct SmoothFaces {
    /// A copy of the body, whose faces' surfaces the geodesics run on.
    body: Body,
    /// The faces, in the walk's order.
    faces: Vec<FaceId>,
    /// Which of `faces` each is joined to across a smooth edge.
    joined: Vec<Vec<usize>>,
    /// Their record indices in the body it was asked of.
    members: Vec<usize>,
}

impl SmoothFaces {
    /// The region of face `face` of `body` (record indices through `order`) at `angle` radians.
    ///
    /// # Errors
    /// [`Error::Argument`] for an angle not strictly between 0 and a right angle, or a face index
    /// past the order or with no surface; the kernel's refusals as for
    /// [`super::tangent_face_chain_ordered`].
    pub fn of(body: &Body, order: &Order, face: usize, angle: f64) -> Result<Self> {
        if !angle_ok(angle) {
            return Err(Error::Argument);
        }
        let (copy, mapped) = body.copy_with_order(order)?;
        let (faces, joined, members) = with_body("smooth_faces", &copy, |k, b| {
            let Some(&f0) = mapped.faces.get(face) else {
                return Ok(Err(Error::Argument));
            };
            let mut smooth = Smooth {
                known: BTreeMap::new(),
            };
            let ids = region(k, b, f0, &mapped.edges, &mut smooth, angle)?;
            let mut joined = vec![Vec::new(); ids.len()];
            // a face alone is joined to none
            let several = ids.iter().zip(&mut joined).filter(|_| ids.len() > 1);
            for (&f, joined) in several {
                for e in solidcore::topology::face::p4::edges(b, f, None, false, None)? {
                    let across = solidcore::query::edge::edge_faces(b, e)?;
                    if across.len() != 2
                        || !matches!(smooth.of(k, b, e, angle)?, Some(Tangency::Tangent))
                    {
                        continue;
                    }
                    for g in across.into_iter().filter(|&g| g != f) {
                        if let Some(j) = index_of(&ids, g).filter(|j| !joined.contains(j)) {
                            joined.push(j);
                        }
                    }
                }
            }
            let members: Option<Vec<usize>> =
                ids.iter().map(|&f| index_of(&mapped.faces, f)).collect();
            Ok(members
                .map(|members| (ids, joined, members))
                .ok_or(Error::Argument))
        })??;
        Ok(Self {
            body: copy,
            faces,
            joined,
            members,
        })
    }

    /// The faces, record indices, the one the region was asked of first.
    #[must_use]
    pub fn members(&self) -> &[usize] {
        &self.members
    }

    /// The faces with the one of record index `face` first. None where it is not among them.
    fn starting_at(&self, face: usize) -> Option<FacesInOrder> {
        let first = self.members.iter().position(|&m| m == face)?;
        let others = (0..self.members.len()).filter(|&i| i != first);
        let order: Vec<usize> = std::iter::once(first).chain(others).collect();
        let at = |i: &usize| order.iter().position(|o| o == i);
        let joined = order.iter().filter_map(|&i| self.joined.get(i));
        Some(FacesInOrder {
            ids: order
                .iter()
                .filter_map(|&i| self.faces.get(i).copied())
                .collect(),
            joined: joined
                .map(|to| to.iter().filter_map(at).collect())
                .collect(),
            records: order
                .iter()
                .filter_map(|&i| self.members.get(i).copied())
                .collect(),
        })
    }
}

/// A region's faces as the kernel takes them: the faces, which of them each is joined to (places
/// among them) and their record indices.
struct FacesInOrder {
    ids: Vec<FaceId>,
    joined: Vec<Vec<usize>>,
    records: Vec<usize>,
}

/// The kernel faces of `face`'s region (module notes), `face` first.
fn region(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    edge_list: &[EdgeId],
    smooth: &mut Smooth,
    angle: f64,
) -> solidcore::Result<Vec<FaceId>> {
    let mut chain = vec![face];
    face_walk(k, b, &mut chain, edge_list, smooth, angle)?;
    Ok(chain)
}

/// The chain of edges bounding `face`'s smooth region that runs on tangentially from its edge
/// `edge` (record indices, through `order`), at `angle` radians (module notes).
///
/// # Errors
/// [`Error::Argument`] for an angle not strictly between 0 and a right angle, or an index past
/// the order or naming an edge that does not bound the face; the kernel's refusals as for
/// [`super::tangent_face_chain_ordered`].
pub fn boundary_chain(
    body: &Body,
    order: &Order,
    face: usize,
    edge_index: usize,
    angle: f64,
) -> Result<BoundaryChain> {
    if !angle_ok(angle) {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("boundary_chain", &copy, |k, b| {
        let (Some(&f0), Some(&e0)) = (mapped.faces.get(face), mapped.edges.get(edge_index)) else {
            return Ok(Err(Error::Argument));
        };
        if !edge::faces(b, e0, None)?.contains(&f0) {
            return Ok(Err(Error::Argument));
        }
        let mut smooth = Smooth {
            known: BTreeMap::new(),
        };
        let inside = region(k, b, f0, &mapped.edges, &mut smooth, angle)?;
        let mut pieces: Vec<(EdgeId, FaceId)> = vec![(e0, f0)];
        let mut stops = Vec::new();
        let mut before: Vec<(EdgeId, FaceId)> = Vec::new();
        let ends = [edge::end_vertex(b, e0)?, edge::start_vertex(b, e0)?];
        let closed_edge = ends[0].is_some() && ends[0] == ends[1];
        for (way, first) in ends.into_iter().enumerate() {
            if closed_edge {
                break;
            }
            let (mut e, mut on, mut at) = (e0, f0, first);
            while let Some(v) = at {
                let mut onward: Vec<(EdgeId, FaceId)> = Vec::new();
                let mut closes = false;
                for f in vertex::edges(b, v, None)? {
                    if f == e {
                        continue;
                    }
                    let mut faces = edge::faces(b, f, None)?;
                    faces.sort_unstable();
                    faces.dedup();
                    let ours: Vec<FaceId> = faces
                        .iter()
                        .copied()
                        .filter(|g| inside.contains(g))
                        .collect();
                    // onto another face: along one face the source is the edge picked
                    let Some(&g) = ours.iter().find(|&&g| g != on) else {
                        continue;
                    };
                    if ours.len() == 2
                        && matches!(smooth.of(k, b, f, angle)?, Some(Tangency::Tangent))
                    {
                        continue; // inside the region
                    }
                    if !turn_at(k, b, e, f, v)?.is_some_and(|turn| turn < angle) {
                        continue;
                    }
                    if pieces.iter().chain(&before).any(|(p, _)| *p == f) {
                        closes = true;
                        continue;
                    }
                    if !onward.iter().any(|(p, _)| *p == f) {
                        onward.push((f, g));
                    }
                }
                match onward[..] {
                    [(f, g)] if !closes => {
                        if way == 0 {
                            pieces.push((f, g));
                        } else {
                            before.push((f, g));
                        }
                        let [s, t] = [edge::start_vertex(b, f)?, edge::end_vertex(b, f)?];
                        at = if s == Some(v) { t } else { s };
                        (e, on) = (f, g);
                    }
                    _ => {
                        if !closes {
                            let p = vertex::point(b, v)?;
                            stops.push([p.x, p.y, p.z]);
                        }
                        at = None;
                    }
                }
            }
        }
        before.reverse();
        before.extend(pieces);
        let mut out = Vec::new();
        for (e, f) in before {
            let (Some(edge), Some(face)) = (index_of(&mapped.edges, e), index_of(&mapped.faces, f))
            else {
                return Ok(Err(Error::Exception));
            };
            out.push(ChainPiece { edge, face });
        }
        Ok(Ok(BoundaryChain { pieces: out, stops }))
    })?
}

/// `curve` over `range` of its record parameter, lying on face `face` of the region `on` (a record
/// index), offset `distance` along the surface to `side` (about the face's surface's own normal, as
/// [`crate::curve::offset_on_surface_over`]) and on across the smooth edges (module notes), within
/// `tolerance`. `on_face(f, p)` says
/// whether the point `p` lies on face `f` (record index) within its trims: each leg is read
/// against it, so a geodesic that runs over a trim (a hole) leaves.
///
/// # Errors
/// [`Error::Argument`] for a distance or a tolerance not finite and positive, a distance past the
/// coordinate bound, a traced intersection curve, a curve or range the record or the kernel's
/// constructors refuse, or a face not in the region; [`Error::OffsetPastTolerance`] for a fit still past `tolerance`
/// at the most stations; [`Error::Record`] for an offset the record cannot hold; the kernel's
/// refusals otherwise (a geodesic leaving the region, a station off the face, a singular
/// surface, an offset folding over itself, a geodesic running over more than [`MAX_LEGS`]
/// faces).
#[allow(clippy::too_many_arguments)]
pub fn offset_across_faces(
    on: &SmoothFaces,
    face: usize,
    curve: &Curve,
    range: [f64; 2],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    on_face: &dyn Fn(usize, [f64; 3]) -> bool,
) -> Result<AcrossOffset> {
    offset_across_faces_measured(
        on,
        face,
        curve,
        range,
        distance,
        side,
        tolerance,
        on_face,
        OffsetMeasure::Surface,
    )
}

/// [`offset_across_faces`] with the distance measured as `measure` says (#34047): along the
/// faces, or in a straight line (each point that far from the curve in 3D, on the faces).
///
/// # Errors
/// As [`offset_across_faces`]; for [`OffsetMeasure::Straight`] also the kernel's refusal of a
/// station with no point of the faces that far in a straight line.
#[allow(clippy::too_many_arguments)]
pub fn offset_across_faces_measured(
    on: &SmoothFaces,
    face: usize,
    curve: &Curve,
    range: [f64; 2],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    on_face: &dyn Fn(usize, [f64; 3]) -> bool,
    measure: OffsetMeasure,
) -> Result<AcrossOffset> {
    offset_across_faces_legs(
        on, face, curve, range, distance, side, tolerance, on_face, MAX_LEGS, measure,
    )
}

/// [`offset_across_faces`] with at most `max_legs` legs to a geodesic.
#[allow(clippy::too_many_arguments)]
fn offset_across_faces_legs(
    on: &SmoothFaces,
    face: usize,
    curve: &Curve,
    range: [f64; 2],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    on_face: &dyn Fn(usize, [f64; 3]) -> bool,
    max_legs: usize,
    measure: OffsetMeasure,
) -> Result<AcrossOffset> {
    let made = across_faces(
        on,
        face,
        curve,
        range,
        distance,
        side,
        tolerance,
        on_face,
        max_legs,
        measure,
        Ask::Offset,
    )?;
    match made {
        Told::Offset(made) => Ok(*made),
        _ => Err(Error::Exception),
    }
}

/// Where the geodesics of [`offset_across_faces`] end at `params` of its offset over `range`, in
/// that order, for a caller that asks between the stations it was made from
/// ([`AcrossOffset::ends`]); none for one that leaves the region. `params` are the offset's own
/// parameters, which are those of the kernel's form of `curve`: `range` is the record's, and on a
/// circle or an ellipse the two differ ([`crate::curve::offset_source_parameter`]).
///
/// # Errors
/// As [`offset_across_faces`], but the fit's and a geodesic's leaving; [`Error::Argument`] for a
/// parameter outside the offset's own interval. `measure` as [`offset_across_faces_measured`]'s.
#[allow(clippy::too_many_arguments)]
pub fn ends_across_faces(
    on: &SmoothFaces,
    face: usize,
    curve: &Curve,
    range: [f64; 2],
    params: &[f64],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    on_face: &dyn Fn(usize, [f64; 3]) -> bool,
    measure: OffsetMeasure,
) -> Result<Vec<Option<StationEnd>>> {
    let told = across_faces(
        on,
        face,
        curve,
        range,
        distance,
        side,
        tolerance,
        on_face,
        MAX_LEGS,
        measure,
        Ask::Ends(params),
    )?;
    match told {
        Told::Ends(ends) => Ok(ends),
        _ => Err(Error::Exception),
    }
}

/// Whether the geodesics of [`offset_across_faces`] stay on the faces over `range`, a sliver of
/// the curve: only its two ends are shot and no offset is fitted, for a caller that asks it of
/// many slivers to find the runs whose geodesics stay.
///
/// # Errors
/// As [`offset_across_faces`], but the fit's: a geodesic leaving the region above all. `measure` as
/// [`offset_across_faces_measured`]'s.
#[allow(clippy::too_many_arguments)]
pub fn stays_across_faces(
    on: &SmoothFaces,
    face: usize,
    curve: &Curve,
    range: [f64; 2],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    on_face: &dyn Fn(usize, [f64; 3]) -> bool,
    measure: OffsetMeasure,
) -> Result<()> {
    across_faces(
        on,
        face,
        curve,
        range,
        distance,
        side,
        tolerance,
        on_face,
        MAX_LEGS,
        measure,
        Ask::Stays,
    )
    .map(|_| ())
}

/// What [`across_faces`] is asked of the geodesics.
#[derive(Clone, Copy)]
enum Ask<'a> {
    /// The offset fitted to them ([`offset_across_faces`]).
    Offset,
    /// Whether they stay ([`stays_across_faces`]).
    Stays,
    /// Their ends at these parameters ([`ends_across_faces`]).
    Ends(&'a [f64]),
}

/// What [`across_faces`] answers, as asked.
enum Told {
    Offset(Box<AcrossOffset>),
    Stays,
    Ends(Vec<Option<StationEnd>>),
}

/// What [`offset_across_faces`], [`stays_across_faces`] and [`ends_across_faces`] share: the checks
/// of what is asked, then the asking.
#[allow(clippy::too_many_arguments)]
fn across_faces(
    on: &SmoothFaces,
    face: usize,
    curve: &Curve,
    range: [f64; 2],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    on_face: &dyn Fn(usize, [f64; 3]) -> bool,
    max_legs: usize,
    measure: OffsetMeasure,
    ask: Ask<'_>,
) -> Result<Told> {
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(distance) || !coord_ok(&[distance]) || !positive(tolerance) {
        return Err(Error::Argument);
    }
    if matches!(curve, Curve::SurfaceIntersection { .. })
        || check_curve(curve, &mut Budget::input()).is_err()
        || check_interval(&range, curve.natural()).is_err()
    {
        return Err(Error::Argument);
    }
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    let side = match side {
        OffsetSide::Left => Side::Left,
        OffsetSide::Right => Side::Right,
    };
    let Some(FacesInOrder {
        ids,
        joined,
        records,
    }) = on.starting_at(face)
    else {
        return Err(Error::Argument);
    };
    read_body("offset_across_faces", &on.body, |k, b| {
        let mut faces = Vec::new();
        for &f in &ids {
            let data = b.face(f)?;
            let Some(surface) = data.surface.as_ref() else {
                return Ok(Err(Error::Argument));
            };
            faces.push((surface, data.uv_domain));
        }
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        // the caller reads its faces by record index
        let held =
            |i: usize, p: Point3| records.get(i).is_some_and(|&r| on_face(r, [p.x, p.y, p.z]));
        // a station's end with its face's record index
        let told = |e: &solidcore::curve::geodesic_across::StationEnd| {
            records.get(e.face).map(|&face| StationEnd {
                t: e.t,
                point: e.point.to_array(),
                face,
            })
        };
        if let Ask::Ends(params) = ask {
            let within = made.interval.min()..=made.interval.max();
            if !params.iter().all(|t| within.contains(t)) {
                return Ok(Err(Error::Argument));
            }
            return Ok(geodesic_ends_across(
                k,
                &made.curve,
                params,
                &faces,
                &joined,
                &held,
                distance,
                side,
                tolerance,
                max_legs,
                measure.kernel(),
            )
            .map(|ends| Told::Ends(ends.iter().map(|e| e.as_ref().and_then(told)).collect()))
            .map_err(|e| crate::error::status(e.into_solid_error())));
        }
        if matches!(ask, Ask::Stays) {
            return Ok(geodesics_stay_across(
                k,
                &made.curve,
                &made.interval,
                &faces,
                &joined,
                &held,
                distance,
                side,
                tolerance,
                max_legs,
                measure.kernel(),
            )
            .map(|()| Told::Stays)
            .map_err(|e| crate::error::status(e.into_solid_error())));
        }
        let made_across = match geodesic_offset_across(
            k,
            &made.curve,
            &made.interval,
            &faces,
            &joined,
            &held,
            distance,
            side,
            tolerance,
            max_legs,
            measure.kernel(),
        ) {
            Ok(made) => made,
            Err(e) => return Ok(Err(crate::error::status(e.into_solid_error()))),
        };
        let (fit, worst) = (&made_across.offset.curve, made_across.offset.worst);
        if worst > tolerance {
            return Ok(Err(Error::OffsetPastTolerance { tolerance, worst }));
        }
        let held = record_of(k, fit, &fit.natural_interval())?;
        Ok(match solidcore_convert::record_curve(held.curve) {
            Ok(c) => Ok(Told::Offset(Box::new(AcrossOffset {
                curve: c,
                deviation: worst,
                ends: made_across.ends.iter().filter_map(told).collect(),
                crossed: made_across.crossed,
            }))),
            Err(Invalid(why)) => Err(Error::Record(why.to_owned())),
        })
    })?
}

#[cfg(test)]
// The tests' closed forms (sin, cos, the hole's distance); ops itself computes none.
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers
#[allow(clippy::disallowed_methods)]
mod tests;
