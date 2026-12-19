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
//! **The offset** ([`offset_across_faces`]): the end of the geodesic of the length asked leaving
//! the curve square to it, at stations along the curve, as the kernel's single-face offset
//! (`solidcore::curve::geodesic_offset`) shoots it: first on the curve's own face
//! ([`geodesic_end`], so a station whose geodesic stays on that face's parameter box ends exactly
//! where the single-face offset puts it); where it leaves the box, in legs ([`geodesic_from`],
//! which stops at the box's side): at the side, the face of the region across a smooth edge whose
//! surface holds that point within the tolerance takes it on, from that point, along the leg's
//! direction there, for the length left. Each leg is read against the trims of its face (the
//! caller's `on_face`, at [`LEG_SAMPLES`] points along it, as the caller's outline cut reads the
//! offset), and the crossing point against the next face's: a leg that runs over a trim (a hole,
//! a trim inside the box) or a side with no such face (a crease, the sheet's edge) ends the
//! station: it is refused as leaving the surface, the word the single-face offset uses, so a caller that keeps the runs of the curve whose geodesics stay
//! keeps them here too. The curve's direction is carried along each leg as the single-face offset
//! carries it (at a fixed angle to the geodesic's direction, in the tangent plane), its sign kept
//! across each crossing where the next face's own normal may face the other way. The stations'
//! ends are fitted by a cubic B-spline on the curve's own parameter, the stations doubled from 17
//! (to at most [`MAX_STATIONS`]) until the fit lies within the tolerance of the geodesic shot at
//! the middle of every span, and an offset whose ends run back against the carried directions
//! (folding over itself) is refused: the single-face offset's rules.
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

use solidcore::curve::curve::Curve as KCurve;
use solidcore::curve::from_parameters::{from_parameters, record_of};
use solidcore::curve::geodesic_offset::{geodesic_end, geodesic_from, Side, MAX_STATIONS};
use solidcore::geom::extent1d::Extent1d;
use solidcore::geom::extent2d::Extent2d;
use solidcore::math::Point2;
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::nurbs::crv_fit::p1::ParamMethod;
use solidcore::query::edge_turn::turn_at;
use solidcore::query::tangent_edge::Tangency;
use solidcore::surface::surface::p4::NoObject;
use solidcore::surface::surface::p5::DropPointOptions;
use solidcore::surface::surface::Surface;
use solidcore::topology::{edge, vertex};
use solidcore::{Brep, EdgeId, FaceId, Kernel, Point3, SolidError, Vec3};
use solidcore_record::brep::{check_curve, check_interval, Budget, Curve, Invalid};

use super::{angle_ok, face_walk, index_of, Smooth};
use crate::curve::OffsetSide;
use crate::session::with_body;
use crate::sweep::coord_ok;
use crate::{Body, Error, Order, Result};

const OP: &str = "tangent::offset_across_faces";

/// The stations the fit starts from: the single-face offset's.
const FIRST_STATIONS: usize = 17;

/// The most faces one geodesic runs over: past it the station is refused as running over too
/// many faces, not as leaving (a geodesic that crosses more smooth edges than any sheet a curve
/// is offset on has in a row).
pub const MAX_LEGS: usize = 64;

/// The points along each leg (its end among them) read against its face's trims.
pub const LEG_SAMPLES: usize = 32;

/// The refusal of a station whose geodesic leaves the region: the single-face offset's word.
fn leaves() -> SolidError {
    SolidError::invalid_input(
        OP,
        "the offset leaves the surface: a geodesic reaches a crease or the edge of the faces joined smoothly",
    )
}

/// The refusal of a station whose geodesic runs over more faces than the legs allowed: not the
/// outline, so a caller does not cut the offset as if it had left.
fn too_many_legs() -> SolidError {
    SolidError::invalid_input(
        OP,
        "a geodesic of the offset runs over more faces than allowed (MAX_LEGS)",
    )
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// Whether `e` is the single-face offset's (or this one's) refusal of a geodesic leaving.
fn is_leaving(e: &SolidError) -> bool {
    e.to_string().contains("leaves the surface")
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

/// A curve offset along a face and on across smooth edges ([`offset_across_faces`]).
#[derive(Clone, Debug, PartialEq)]
pub struct AcrossOffset {
    /// The offset: a cubic spline on the curve's own parameters through the stations' ends.
    pub curve: Curve,
    /// The largest distance found, at the middle of each span, between the offset and the end
    /// of the geodesic shot there: measured, not proved.
    pub deviation: f64,
    /// Some station's geodesic went on across a smooth edge onto another face.
    pub crossed: bool,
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
        let mut out = Vec::with_capacity(before.len());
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

/// The geodesic shooting of one offset across the region (module notes).
struct Across<'a> {
    k: &'a Kernel,
    curve: &'a KCurve,
    /// The region's faces' surfaces and parameter boxes, the curve's own face first.
    faces: Vec<(FaceId, &'a Surface, Extent2d)>,
    /// Each of `faces`' record index, for `on_face`.
    records: Vec<usize>,
    /// Whether a point lies on a face (record index) within its trims: the caller's reading.
    on_face: &'a dyn Fn(usize, [f64; 3]) -> bool,
    /// The most legs a geodesic runs ([`MAX_LEGS`]).
    max_legs: usize,
    /// Which faces of the region each one is joined to smoothly, by index into `faces`.
    joined: Vec<Vec<usize>>,
    distance: f64,
    side: Side,
    tolerance: f64,
}

impl Across<'_> {
    /// Whether `p` lies on face `i` (into `faces`) within its trims.
    fn on(&self, i: usize, p: Point3) -> bool {
        self.records
            .get(i)
            .is_some_and(|&r| (self.on_face)(r, [p.x, p.y, p.z]))
    }

    /// The surface's own unit normal (`S_u x S_v`) at its point nearest `p` and that point's
    /// distance from `p`, on face `i`.
    fn normal(&self, i: usize, p: Point3) -> solidcore::Result<Option<(Vec3, f64)>> {
        let Some((_, surface, domain)) = self.faces.get(i) else {
            return Ok(None);
        };
        let foot =
            surface.drop_point::<NoObject>(self.k, p, domain, &DropPointOptions::default())?;
        if !foot.success {
            return Ok(None);
        }
        let uv: Point2 = foot.result_uv;
        let (q, su, sv) = surface.evaluate_1st_derivatives(self.k, uv, false, false)?;
        Ok(su.cross(sv).unitize().ok().map(|n| (n, q.distance(p))))
    }

    /// The end of the geodesic leaving the curve at `t` and the curve's direction carried to it.
    fn end_at(&self, t: f64, crossed: &mut bool) -> solidcore::Result<(Point3, Vec3)> {
        let k = self.k;
        let &(_, surface, domain) = self
            .faces
            .first()
            .ok_or_else(|| invalid("an offset on no face"))?;
        match geodesic_end(
            k,
            surface,
            &domain,
            self.curve,
            t,
            self.distance,
            self.side,
            self.tolerance,
        ) {
            Ok(end) => return Ok(end),
            Err(e) if is_leaving(&e) => {}
            Err(e) => return Err(e),
        }
        // in legs: the start as the single-face offset takes it
        let c = self.curve.evaluate(k, t, 1, false, true)?;
        let (Some(&p), Some(&tangent)) = (c.first(), c.get(1)) else {
            return Err(invalid("a curve's derivatives"));
        };
        let (n, _) = self
            .normal(0, p)?
            .ok_or_else(|| invalid("a station of the curve with no foot on the surface"))?;
        let carried = (tangent - n * tangent.dot(n))
            .unitize()
            .map_err(|_| invalid("a curve with no tangent along the surface at a station"))?;
        let across = n.cross(carried);
        let w = match self.side {
            Side::Left => across,
            Side::Right => -across,
        };
        self.legs(p, w, carried, crossed)
    }

    /// The geodesic from `p` along `w` on the curve's own face for the offset's length, on across
    /// the region's smooth edges; `carried` the curve's direction at `p`.
    fn legs(
        &self,
        p: Point3,
        w: Vec3,
        carried: Vec3,
        crossed: &mut bool,
    ) -> solidcore::Result<(Point3, Vec3)> {
        let k = self.k;
        let (mut face, mut p, mut w, mut carried) = (0usize, p, w, carried);
        let mut left = self.distance;
        let settle = 0.1 * self.tolerance;
        for _ in 0..self.max_legs {
            let (_, surface, domain) = self.faces.get(face).ok_or_else(leaves)?;
            let (n0, _) = self.normal(face, p)?.ok_or_else(leaves)?;
            // the carried direction keeps its angle to the geodesic's: its sign against `w x n`
            let sign = if carried.dot(w.cross(n0)) < 0.0 {
                -1.0
            } else {
                1.0
            };
            // a geodesic that starts on the box's side moving out has run nothing on this face
            let (ran, q, along) =
                match geodesic_from(k, surface, domain, p, w, left, self.tolerance) {
                    Ok(leg) => {
                        // a leg running over its face's trims has left the faces
                        let ivl = leg.curve.natural_interval();
                        for i in 1..=LEG_SAMPLES {
                            #[allow(clippy::cast_precision_loss)] // LEG_SAMPLES is small
                            let t = ivl.min()
                                + (ivl.max() - ivl.min()) * (i as f64 / LEG_SAMPLES as f64);
                            let d = leg.curve.evaluate(k, t, 0, false, true)?;
                            if !d.first().is_some_and(|&x| self.on(face, x)) {
                                return Err(leaves());
                            }
                        }
                        let ran = ivl.max();
                        let d = leg.curve.evaluate(k, ran, 1, false, true)?;
                        let (Some(&q), Some(&dq)) = (d.first(), d.get(1)) else {
                            return Err(invalid("a geodesic's derivatives"));
                        };
                        (
                            ran,
                            q,
                            dq.unitize()
                                .map_err(|_| invalid("a geodesic with no direction"))?,
                        )
                    }
                    Err(e) if e.to_string().contains("at its start") => (0.0, p, w),
                    Err(e) if is_leaving(&e) => return Err(leaves()),
                    Err(e) => return Err(e),
                };
            let (n1, _) = self.normal(face, q)?.ok_or_else(leaves)?;
            let out = along.cross(n1) * sign;
            if ran >= left - settle {
                return Ok((
                    q,
                    out.unitize()
                        .map_err(|_| invalid("a surface singular on the offset's way"))?,
                ));
            }
            // at the box's side: the joined face whose surface holds the point, within its trims,
            // goes on
            let mut next = None;
            for &g in self.joined.get(face).into_iter().flatten() {
                if self
                    .normal(g, q)?
                    .is_some_and(|(_, gap)| gap <= self.tolerance)
                    && self.on(g, q)
                {
                    next = Some(g);
                    break;
                }
            }
            let Some(g) = next else { return Err(leaves()) };
            *crossed = true;
            left -= ran;
            (face, p, w, carried) = (g, q, along, out);
        }
        Err(too_many_legs())
    }
}

/// `curve` over `range` of its record parameter, lying on face `face` of `body` (record indices
/// through `order`), offset `distance` along the surface to `side` (about the face's surface's
/// own normal, as [`crate::curve::offset_on_surface_over`]) and on across the edges where the
/// faces meet within `angle` radians (module notes), within `tolerance`. `on_face(f, p)` says
/// whether the point `p` lies on face `f` (record index) within its trims: each leg is read
/// against it, so a geodesic that runs over a trim (a hole) leaves.
///
/// # Errors
/// [`Error::Argument`] for a distance or a tolerance not finite and positive, a distance past the
/// coordinate bound, an angle not strictly between 0 and a right angle, a traced intersection
/// curve, a curve or range the record or the kernel's constructors refuse, or a face index past
/// the order or with no surface; [`Error::OffsetPastTolerance`] for a fit still past `tolerance`
/// at the most stations; [`Error::Record`] for an offset the record cannot hold; the kernel's
/// refusals otherwise (a geodesic leaving the region, a station off the face, a singular
/// surface, an offset folding over itself, a geodesic running over more than [`MAX_LEGS`]
/// faces).
#[allow(clippy::too_many_arguments)]
pub fn offset_across_faces(
    body: &Body,
    order: &Order,
    face: usize,
    curve: &Curve,
    range: [f64; 2],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    angle: f64,
    on_face: &dyn Fn(usize, [f64; 3]) -> bool,
) -> Result<AcrossOffset> {
    offset_across_faces_legs(
        body, order, face, curve, range, distance, side, tolerance, angle, on_face, MAX_LEGS,
    )
}

/// [`offset_across_faces`] with at most `max_legs` legs to a geodesic.
#[allow(clippy::too_many_arguments)]
fn offset_across_faces_legs(
    body: &Body,
    order: &Order,
    face: usize,
    curve: &Curve,
    range: [f64; 2],
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
    angle: f64,
    on_face: &dyn Fn(usize, [f64; 3]) -> bool,
    max_legs: usize,
) -> Result<AcrossOffset> {
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(distance) || !coord_ok(&[distance]) || !positive(tolerance) || !angle_ok(angle) {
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
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("offset_across_faces", &copy, |k, b| {
        let Some(&f0) = mapped.faces.get(face) else {
            return Ok(Err(Error::Argument));
        };
        let mut smooth = Smooth {
            known: BTreeMap::new(),
        };
        let ids = region(k, b, f0, &mapped.edges, &mut smooth, angle)?;
        // which region faces each is joined to across a smooth edge
        let mut joined = vec![Vec::new(); ids.len()];
        for (i, &f) in ids.iter().enumerate() {
            for e in solidcore::topology::face::p4::edges(b, f, None, false, None)? {
                let across = solidcore::query::edge::edge_faces(b, e)?;
                if across.len() != 2
                    || !matches!(smooth.of(k, b, e, angle)?, Some(Tangency::Tangent))
                {
                    continue;
                }
                for g in across {
                    if let Some(j) = index_of(&ids, g) {
                        if j != i && !joined.get(i).is_some_and(|l: &Vec<usize>| l.contains(&j)) {
                            if let Some(l) = joined.get_mut(i) {
                                l.push(j);
                            }
                        }
                    }
                }
            }
        }
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let b: &Brep = b;
        let mut faces = Vec::with_capacity(ids.len());
        let mut records = Vec::with_capacity(ids.len());
        for &f in &ids {
            let data = b.face(f)?;
            let (Some(surface), Some(r)) = (data.surface.as_ref(), index_of(&mapped.faces, f))
            else {
                return Ok(Err(Error::Argument));
            };
            faces.push((f, surface, data.uv_domain));
            records.push(r);
        }
        let across = Across {
            k,
            curve: &made.curve,
            faces,
            records,
            on_face,
            max_legs,
            joined,
            distance,
            side,
            tolerance,
        };
        let mut crossed = false;
        let fit = match fitted(k, &made.interval, tolerance, |t| {
            across.end_at(t, &mut crossed)
        }) {
            Ok(fit) => fit,
            Err(e) => return Ok(Err(crate::error::status(e))),
        };
        if fit.1 > tolerance {
            return Ok(Err(Error::OffsetPastTolerance {
                tolerance,
                worst: fit.1,
            }));
        }
        let held = record_of(k, &fit.0, &fit.0.natural_interval())?;
        Ok(match solidcore_convert::record_curve(held.curve) {
            Ok(c) => Ok(AcrossOffset {
                curve: c,
                deviation: fit.1,
                crossed,
            }),
            Err(Invalid(why)) => Err(Error::Record(why.to_owned())),
        })
    })?
}

/// The cubic B-spline through the ends `end_at` gives at stations evenly spread over `ivl`, its
/// ends included, and the farthest it lies from the end shot at the middle of a span: the
/// stations doubled from [`FIRST_STATIONS`] while that is past `tolerance` (at most
/// [`MAX_STATIONS`]), an offset whose ends run back against the carried directions refused (the
/// single-face offset's fit and fold rules).
fn fitted(
    k: &Kernel,
    ivl: &Extent1d,
    tolerance: f64,
    mut end_at: impl FnMut(f64) -> solidcore::Result<(Point3, Vec3)>,
) -> solidcore::Result<(KCurve, f64)> {
    if !(ivl.min().is_finite() && ivl.max().is_finite() && ivl.min() < ivl.max()) {
        return Err(invalid("an interval of the curve finite and increasing"));
    }
    let mut count = FIRST_STATIONS;
    loop {
        #[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
        let steps = (count - 1) as f64;
        #[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
        let params: Vec<f64> = (0..count).map(|i| ivl.evaluate(i as f64 / steps)).collect();
        let mut ends = Vec::with_capacity(count);
        let mut carried = Vec::with_capacity(count);
        for &t in &params {
            let (p, c) = end_at(t)?;
            ends.push(p);
            carried.push(c);
        }
        let back = ends
            .windows(2)
            .zip(carried.windows(2))
            .any(|(e, c)| match (e, c) {
                ([p, q], [a, b]) => {
                    let chord = *q - *p;
                    chord.dot(*a) < 0.0 || chord.dot(*b) < 0.0
                }
                _ => false,
            });
        if back {
            return Err(invalid(
                "the offset folds over itself: the distance is past the curve's radius of curvature on the surface",
            ));
        }
        let fit = KCurve::from(BSplineCurve::create_interpolating_curve_with_params(
            ParamMethod::ChordLength,
            3,
            3,
            &ends,
            &[],
            None,
            false,
            Some(&params),
        )?);
        let mut worst = 0.0_f64;
        for (a, b) in params.iter().zip(params.iter().skip(1)) {
            let mid = 0.5 * (a + b);
            worst = worst.max(fit.evaluate_point(k, mid)?.distance(end_at(mid)?.0));
        }
        if worst <= tolerance || count >= MAX_STATIONS {
            return Ok((fit, worst));
        }
        count = (2 * count - 1).min(MAX_STATIONS);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers
mod tests;
