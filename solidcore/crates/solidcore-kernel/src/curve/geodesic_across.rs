//! A curve on a face offset along the surface on across smooth edges onto the faces joined to it
//! (#34046): [`geodesic_offset`](super::geodesic_offset)'s construction with each geodesic
//! carried on from face to face.
//!
//! Not upstream. Each station is shot first on the curve's own face ([`geodesic_end`], so one
//! whose geodesic stays on that face's parameter box ends exactly where the single-face offset
//! puts it). Where it leaves the box it is shot in legs ([`geodesic_leg`], which stops at the
//! box's side): at the side, a face joined to this one (the caller's `joined`) whose surface holds
//! that point within the tolerance, and whose trims hold it (the caller's `on_face`), takes it on
//! from that point, along the leg's direction there, for the length left. Each leg is read
//! against its own face's trims at [`LEG_SAMPLES`] points along it, its end among them, as the
//! caller's outline cut reads the offset (sampled, not exact). A leg that runs over a trim (a
//! hole, a trim inside the box) or a side with no face to take it on (a crease, the sheet's edge)
//! ends the station: refused as [`Overrun::Leaves`], as the single-face offset is, so a caller
//! that keeps the runs whose geodesics stay keeps them here too. Past [`MAX_LEGS`] legs a
//! station is refused as such, not as leaving. Where a geodesic meets a vertex of several faces, the
//! first face joined there may hold the point and still not take it on (it would leave that face at
//! once): the faces round the point are then tried in turn, each once, until one does.
//!
//! Measured in a straight line the geodesic is only what the station's point is searched along
//! ([`super::straight_offset`]): it goes on from face to face the same way, but stops where no face
//! takes it on instead of ending the station, and what it runs over (a trim, a hole) is not read.
//!
//! The curve's direction is carried along each leg as the single-face offset carries it (at a
//! fixed angle to the geodesic's direction, in the tangent plane), its sign kept across each
//! crossing, where the next face's own normal may face the other way. The fit and the fold-over
//! refusal are the single-face offset's ([`fitted`], [`unfolded`]).
//!
//! Measured, not proved: as the single-face offset.

use super::curve::Curve;
use super::geodesic_offset::{
    fitted, geodesic_end, geodesic_leg, geodesic_shot, station_params, unfolded, GeodesicError,
    GeodesicOffset, Overrun, Result, Side,
};
use super::straight_offset::{straight_end, straight_faces, Faces, Measure, Shot};
use crate::error::SolidError;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

const OP: &str = "curve::geodesic_across";

/// The most faces one geodesic runs over: past it the station is refused as running over too
/// many faces, not as leaving (a geodesic that crosses more smooth edges than any sheet a curve
/// is offset on has in a row).
pub const MAX_LEGS: usize = 64;

/// The points along each leg (its end among them) read against its face's trims.
pub const LEG_SAMPLES: usize = 32;

/// The refusal of a station whose geodesic leaves the faces (at a crease, a trim or the edge of
/// the faces joined smoothly): the single-face offset's own.
fn leaves() -> GeodesicError {
    GeodesicError::Overrun(Overrun::Leaves)
}

/// The refusal of a station whose geodesic runs over more faces than the legs allowed: not the
/// outline, so a caller does not cut the offset as if it had left.
fn too_many_legs() -> GeodesicError {
    invalid("a geodesic of the offset runs over more faces than allowed (MAX_LEGS)")
}

fn invalid(reason: &'static str) -> GeodesicError {
    GeodesicError::Kernel(SolidError::invalid_input(OP, reason))
}

/// Where a chain of pieces (each its two end points, in any order) stops: the ends no other end
/// meets within `tolerance`. A run of pieces end to end stops at its two far ends, a closed run
/// nowhere, and a run with a piece left out stops on both sides of the gap. An offset across
/// faces from an edge reports where the chain of edges it was offset from stops so.
#[must_use]
pub fn chain_stops(pieces: &[[Point3; 2]], tolerance: f64) -> Vec<Point3> {
    let all: Vec<Point3> = pieces.iter().flatten().copied().collect();
    all.iter()
        .filter(|&&p| all.iter().filter(|&&q| p.distance(q) <= tolerance).count() == 1)
        .copied()
        .collect()
}

/// Where the geodesic of one station of an offset across faces ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StationEnd {
    /// The station's parameter on the curve, and so on its offset.
    pub t: f64,
    /// The geodesic's end, as shot (the offset's fit passes within its `worst` of it); measured
    /// straight, the point that far from the curve, which may be on the faces where the geodesic
    /// it is searched along leaves them.
    pub point: Point3,
    /// The face (an index into the caller's faces) whose surface it ended on. Its trims were read
    /// where the geodesic came onto it across an edge; on the curve's own face they were not, as
    /// the single-face offset does not read them, so the end may lie past them there. The straight
    /// measure's polish on from there does not read them either.
    pub face: usize,
}

/// An offset across faces ([`geodesic_offset_across`]).
#[derive(Clone, Debug)]
pub struct AcrossFaces {
    /// The offset and its fit, as the single-face offset gives them.
    pub offset: GeodesicOffset,
    /// The end of every geodesic shot for it, at the stations and the middles between them it was
    /// measured at, in the order of the parameter.
    pub ends: Vec<StationEnd>,
    /// Some station's geodesic went on across a smooth edge onto another face.
    pub crossed: bool,
}

/// `curve` over `interval` of its parameter, lying on the first of `faces` (each a surface and
/// its parameter box), offset `distance` along the surface to `side` and on across the faces
/// `joined` lists for each (indices into `faces`), within `tolerance` where the measure allows
/// (module notes). `on_face(i, p)` says whether `p` lies on face `i` within its trims; at most
/// `max_legs` legs ([`MAX_LEGS`]) to a geodesic. `measure`: the distance along the surface, or in
/// a straight line (#34047, [`super::straight_offset`]: the station's point searched for along its
/// geodesic across the faces and polished on the faces, moving on to a joined face where the
/// polish steps off one).
///
/// # Errors
/// [`Overrun::Leaves`] for a geodesic leaving the faces or, measured straight, a point off them;
/// [`Overrun::Folds`] for ends that fold over; `InvalidInput` for no face, an interval not finite
/// and increasing, a geodesic past `max_legs` faces, the single-face offset's refusals of a
/// station, and the straight measure's (no point that far); those of the evaluations, the drops and
/// the fit.
#[allow(clippy::too_many_arguments)]
pub fn geodesic_offset_across(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    faces: &[(&Surface, Extent2d)],
    joined: &[Vec<usize>],
    on_face: &dyn Fn(usize, Point3) -> bool,
    distance: f64,
    side: Side,
    tolerance: f64,
    max_legs: usize,
    measure: Measure,
) -> Result<AcrossFaces> {
    let ivl = *interval;
    if !(ivl.min().is_finite() && ivl.max().is_finite() && ivl.min() < ivl.max()) {
        return Err(invalid("an interval of the curve finite and increasing"));
    }
    if faces.is_empty() {
        return Err(invalid("an offset on no face"));
    }
    let across = Across {
        k,
        curve,
        faces,
        on_face,
        max_legs,
        joined,
        distance,
        side,
        tolerance,
        straight: straight_faces(k, faces, joined, on_face, measure)?,
    };
    let crossed = std::cell::Cell::new(false);
    // each station once: a fit that doubles its stations asks for the ones it had again, and
    // for the middles it measured at as stations
    let shot = std::cell::RefCell::new(std::collections::BTreeMap::new());
    let end_at = |t: f64| {
        if let Some(&end) = shot.borrow().get(&t.to_bits()) {
            return Ok(end);
        }
        let mut c = false;
        let end = across.station(t, &mut c)?;
        if c {
            crossed.set(true);
        }
        shot.borrow_mut().insert(t.to_bits(), end);
        Ok(end)
    };
    let offset = fitted(
        k,
        |count| {
            let params = station_params(&ivl, count);
            let mut ends = Vec::new();
            let mut tangents = Vec::new();
            for &t in &params {
                let (end, tangent, _) = end_at(t)?;
                ends.push(end);
                tangents.push(tangent);
            }
            unfolded(&ends, &tangents)?;
            Ok((params, ends))
        },
        |t| Ok(end_at(t)?.0),
        tolerance,
    )?;
    let mut ends: Vec<StationEnd> = shot
        .borrow()
        .iter()
        .map(|(&t, &(point, _, face))| StationEnd {
            t: f64::from_bits(t),
            point,
            face,
        })
        .collect();
    ends.sort_by(|a, b| a.t.total_cmp(&b.t));
    Ok(AcrossFaces {
        offset,
        ends,
        crossed: crossed.get(),
    })
}

/// Where the geodesics of [`geodesic_offset_across`] end from the curve at `params`, in that order,
/// for a caller that asks between the stations its offset was made from ([`AcrossFaces::ends`]);
/// none for one that leaves the faces.
///
/// # Errors
/// As [`geodesic_offset_across`]'s but the fit's and a geodesic's leaving.
#[allow(clippy::too_many_arguments)]
pub fn geodesic_ends_across(
    k: &Kernel,
    curve: &Curve,
    params: &[f64],
    faces: &[(&Surface, Extent2d)],
    joined: &[Vec<usize>],
    on_face: &dyn Fn(usize, Point3) -> bool,
    distance: f64,
    side: Side,
    tolerance: f64,
    max_legs: usize,
    measure: Measure,
) -> Result<Vec<Option<StationEnd>>> {
    let across = Across {
        k,
        curve,
        faces,
        on_face,
        max_legs,
        joined,
        distance,
        side,
        tolerance,
        straight: straight_faces(k, faces, joined, on_face, measure)?,
    };
    params
        .iter()
        .map(|&t| match across.station(t, &mut false) {
            Ok((point, _, face)) => Ok(Some(StationEnd { t, point, face })),
            Err(e) if e.is_leaving() => Ok(None),
            Err(e) => Err(e),
        })
        .collect()
}

/// Whether the geodesics of [`geodesic_offset_across`] stay on the faces over a sliver of the
/// curve, `interval`, which a caller looking for the runs that stay asks of many: shot at its two
/// ends alone, to the same settling, with no fit between them (over a sliver the offset's
/// stations between the ends say nothing the ends do not).
///
/// # Errors
/// As [`geodesic_offset_across`]'s but the fit's: a geodesic leaving the faces, the two ends
/// folded over each other.
#[allow(clippy::too_many_arguments)]
pub fn geodesics_stay_across(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    faces: &[(&Surface, Extent2d)],
    joined: &[Vec<usize>],
    on_face: &dyn Fn(usize, Point3) -> bool,
    distance: f64,
    side: Side,
    tolerance: f64,
    max_legs: usize,
    measure: Measure,
) -> Result<()> {
    let across = Across {
        k,
        curve,
        faces,
        on_face,
        max_legs,
        joined,
        distance,
        side,
        tolerance,
        straight: straight_faces(k, faces, joined, on_face, measure)?,
    };
    let (a, ta, _) = across.station(interval.min(), &mut false)?;
    let (b, tb, _) = across.station(interval.max(), &mut false)?;
    unfolded(&[a, b], &[ta, tb])
}

/// The geodesic shooting of one offset across the region (module notes).
struct Across<'a> {
    k: &'a Kernel,
    curve: &'a Curve,
    /// The faces' surfaces and parameter boxes, the curve's own face first.
    faces: &'a [(&'a Surface, Extent2d)],
    /// Whether a point lies on a face (index into `faces`) within its trims: the caller's
    /// reading.
    on_face: &'a dyn Fn(usize, Point3) -> bool,
    /// The most legs a geodesic runs ([`MAX_LEGS`]).
    max_legs: usize,
    /// Which faces of the region each one is joined to smoothly, by index into `faces`.
    joined: &'a [Vec<usize>],
    distance: f64,
    side: Side,
    tolerance: f64,
    /// What the straight measure's polish reads; none where the distance is along the faces.
    straight: Option<Faces<'a>>,
}

impl Across<'_> {
    /// Whether `p` lies on face `i` (into `faces`) within its trims.
    fn on(&self, i: usize, p: Point3) -> bool {
        i < self.faces.len() && (self.on_face)(i, p)
    }

    /// The surface's own unit normal (`S_u x S_v`) at its point nearest `p` and that point's
    /// distance from `p`, on face `i`.
    fn normal(&self, i: usize, p: Point3) -> Result<Option<(Vec3, f64)>> {
        let Some((surface, domain)) = self.faces.get(i) else {
            return Ok(None);
        };
        let foot = surface
            .drop_point::<NoObject>(self.k, p, domain, &DropPointOptions::default())
            .map_err(GeodesicError::Kernel)?;
        if !foot.success {
            return Ok(None);
        }
        let uv: Point2 = foot.result_uv;
        let (q, su, sv) = surface
            .evaluate_1st_derivatives(self.k, uv, false, false)
            .map_err(GeodesicError::Kernel)?;
        Ok(su.cross(sv).unitize().ok().map(|n| (n, q.distance(p))))
    }

    /// The offset's point at `t`, the curve's direction carried to it and the face it lies on: the
    /// end of the geodesic of the offset's length, or, measured straight, the point that far from
    /// the curve in a straight line searched for along it ([`super::straight_offset`]).
    fn station(&self, t: f64, crossed: &mut bool) -> Result<(Point3, Vec3, usize)> {
        let Some(faces) = &self.straight else {
            return self.end_at(t, self.distance, crossed);
        };
        let settle = 0.1 * self.tolerance;
        // whether it crossed is read from the face the point lies on: the search shoots past it
        let end = straight_end(faces, self.curve, t, self.distance, settle, |s| {
            self.shot(t, s)
        })?;
        *crossed |= end.2 != 0;
        Ok(end)
    }

    /// The end of the geodesic of length `length` leaving the curve at `t`, the curve's direction
    /// carried to it, and the face it ends on.
    fn end_at(&self, t: f64, length: f64, crossed: &mut bool) -> Result<(Point3, Vec3, usize)> {
        let k = self.k;
        let &(surface, domain) = self
            .faces
            .first()
            .ok_or_else(|| invalid("an offset on no face"))?;
        match geodesic_end(
            k,
            surface,
            &domain,
            self.curve,
            t,
            length,
            self.side,
            self.tolerance,
        ) {
            Ok((end, tangent)) => return Ok((end, tangent, 0)),
            Err(e) if e.is_leaving() => {}
            Err(e) => return Err(e),
        }
        let (p, w, carried) = self.start(t)?;
        self.legs(p, w, carried, length, crossed)
    }

    /// The straight measure's shot of length `length` from the curve at `t` ([`Shot`]): on the
    /// curve's own face, or where that runs off its box, in legs across the faces.
    fn shot(&self, t: f64, length: f64) -> Result<Shot> {
        let &(surface, domain) = self
            .faces
            .first()
            .ok_or_else(|| invalid("an offset on no face"))?;
        let own = geodesic_shot(
            self.k,
            surface,
            &domain,
            self.curve,
            t,
            length,
            self.side,
            self.tolerance,
        )?;
        if own.off.is_none() {
            return Ok(own);
        }
        let (p, w, carried) = self.start(t)?;
        self.run(p, w, carried, length, false, &mut false)
    }

    /// Where the legs of the geodesic leaving the curve at `t` start, as the single-face offset
    /// takes it: its point, its direction and the curve's.
    fn start(&self, t: f64) -> Result<(Point3, Vec3, Vec3)> {
        let c = self
            .curve
            .evaluate(self.k, t, 1, false, true)
            .map_err(GeodesicError::Kernel)?;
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
        Ok((p, w, carried))
    }

    /// The geodesic from `p` along `w` on the curve's own face for `length`, on across the
    /// region's smooth edges; `carried` the curve's direction at `p`. Its end, the direction
    /// carried there and the face it ends on; refused where it leaves the faces before that.
    fn legs(
        &self,
        p: Point3,
        w: Vec3,
        carried: Vec3,
        length: f64,
        crossed: &mut bool,
    ) -> Result<(Point3, Vec3, usize)> {
        let shot = self.run(p, w, carried, length, true, crossed)?;
        if shot.off.is_some() {
            return Err(leaves());
        }
        Ok((shot.end, shot.carried, shot.face))
    }

    /// [`Across::legs`]'s geodesic, or as much of it as the faces take on ([`Shot`]). `trimmed`: a
    /// leg that runs over its face's trims, or that starts on a side of its box curving out across
    /// it, is refused as leaving.
    fn run(
        &self,
        p: Point3,
        w: Vec3,
        carried: Vec3,
        length: f64,
        trimmed: bool,
        crossed: &mut bool,
    ) -> Result<Shot> {
        let k = self.k;
        let (mut face, mut p, mut w, mut carried) = (0usize, p, w, carried);
        let mut left = length;
        let settle = 0.1 * self.tolerance;
        // the faces round the point reached that the geodesic has been on: the one it came from,
        // then those that held the point but did not take it on
        let mut round = vec![face];
        for _ in 0..self.max_legs {
            let (surface, domain) = self.faces.get(face).ok_or_else(leaves)?;
            let (n0, _) = self.normal(face, p)?.ok_or_else(leaves)?;
            // the carried direction keeps its angle to the geodesic's: its sign against `w x n`
            let sign = if carried.dot(w.cross(n0)) < 0.0 {
                -1.0
            } else {
                1.0
            };
            // a geodesic that starts on the box's side moving out has run nothing on this face
            let (ran, q, along) =
                match geodesic_leg(k, surface, domain, p, w, left, self.tolerance, LEG_SAMPLES) {
                    Ok(leg) => {
                        // a leg running over its face's trims has left the faces
                        if trimmed && !leg.along.iter().all(|&x| self.on(face, x)) {
                            return Err(leaves());
                        }
                        (leg.run, leg.end, leg.way)
                    }
                    Err(e) if e.to_string().contains("at its start") => (0.0, p, w),
                    // on the side, curving out across it
                    Err(e) if !trimmed && e.is_leaving() => (0.0, p, w),
                    Err(e) => return Err(e),
                };
            let (n1, _) = self.normal(face, q)?.ok_or_else(leaves)?;
            let out = along.cross(n1) * sign;
            if ran >= left - settle {
                return Ok(Shot {
                    end: q,
                    carried: out
                        .unitize()
                        .map_err(|_| invalid("a surface singular on the offset's way"))?,
                    face,
                    off: None,
                });
            }
            // at the box's side: a face joined to this one whose surface holds the point, within
            // its trims, goes on. One that the geodesic runs out of within the settling (at a
            // vertex, the face beside the one it goes into) has not carried it on: the next of the
            // faces round the point does, each tried once, so that no two pass it back and forth
            if ran > settle {
                round = vec![face];
            }
            let mut next = None;
            'round: for &f in &round {
                for &g in self.joined.get(f).into_iter().flatten() {
                    if !round.contains(&g)
                        && self
                            .normal(g, q)?
                            .is_some_and(|(_, gap)| gap <= self.tolerance)
                        && self.on(g, q)
                    {
                        next = Some(g);
                        break 'round;
                    }
                }
            }
            let Some(g) = next else {
                return Ok(Shot {
                    end: q,
                    carried: out.unitize().map_err(|_| leaves())?,
                    face,
                    off: Some(along),
                });
            };
            round.push(g);
            *crossed = true;
            left -= ran;
            (face, p, w, carried) = (g, q, along, out);
        }
        Err(too_many_legs())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // test helpers
mod tests;
