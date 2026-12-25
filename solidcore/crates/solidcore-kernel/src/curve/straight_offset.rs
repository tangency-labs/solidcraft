//! A curve on a face offset by a straight (3D) distance (#34047): the curve whose points lie the
//! distance in a straight line from the curve, on the face: where the tube of that radius about
//! the curve (the balls of that radius centred on the curve, a ball rolled along it) meets the
//! face, on the offset's side. One station's point, for the surface measure's construction
//! ([`geodesic_offset`](super::geodesic_offset) on one face,
//! [`geodesic_offset_across`](super::geodesic_across) across smooth edges), which fits and checks
//! the points as it does its own.
//!
//! Not upstream. A point `Q` of the tube about the curve `C` has its foot `P = C(t)` with
//! `|Q - P| = d` and `(Q - P) . T = 0` (`T` the curve's unit tangent at `t`). At each station:
//! - The guess: along the geodesic the surface measure shoots from `P` (square to the curve, on
//!   the offset's side, across smooth edges where the caller's shot goes on), the first point
//!   whose chord from `P` is `d`. A geodesic's chord `c(s)` after length `s` grows at most as fast
//!   as `s` (`c(s) <= s`, `c'(s) <= 1`), so from `s = d` the step `s + (d - c(s))` never passes the
//!   first length whose chord is `d`; a secant step is tried first and that step taken instead
//!   where the secant's shot runs off the faces or its chord falls. Once a length past it is
//!   found, the two are closed in on by false position and halving in turn. Where the chord stops
//!   growing before it reaches `d` (the face turns back nearer the curve than `d`) the station is
//!   refused, not cut as a geodesic leaving the face is. A wavy face whose chord dips and then
//!   grows past `d` farther on has a point there that is not looked for: refused too.
//! - Where the geodesic runs off the faces before that, the faces are carried on past the side it
//!   crosses by their tangent planes there, on which it goes on straight; the guess is the point of
//!   that line whose chord is `d`. The geodesic is only the way to a guess, and where the surface
//!   bends it and the plane square to the curve part: it can run off beside a point `Q` that is on
//!   the face. So its leaving says nothing of the station, which the polish tells.
//! - The polish: Newton's rule on the face's `(u, v)` for `|S - P|^2 = d^2` and `(S - P) . T = 0`,
//!   its matrix `[2 (S - P) . S_u, 2 (S - P) . S_v; T . S_u, T . S_v]`, until a step moves the
//!   point less than the settling (a tenth of the tolerance). It runs on the same carried-on
//!   surface: past a side of the parameter box (across a periodic seam it wraps) `S` is
//!   `S + S_u du + S_v dv + S_uv du dv` from the box's nearest `(u, v)`, which meets the surface
//!   with one tangent plane, so a guess or a step past the side is no end and Newton comes back from
//!   it where the point lies short of it. Where a face joined there (the caller's adjacency) holds
//!   the point nearer, within its trims, it goes on on that one. The station leaves the faces where
//!   the point it settles on lies past the side by more than the settling, or than the geodesics
//!   read as on it (`EFF_ZERO_DEG` in the parameter) where no face goes on there. A singular matrix
//!   (the tube grazing the face) is no point there. On a plane, a cylinder from a ruling
//!   or a circle and a sphere from a great circle the geodesic lies in the plane square to the
//!   curve, so the guess already holds both equations and the polish moves nothing.
//!
//! The direction returned with the point (for the fold-over check) is the curve's direction the
//! guess's geodesic carried there.
//!
//! Measured, not proved: as the surface measure.

use super::curve::Curve;
use super::geodesic_offset::{GeodesicError, Overrun, Result};
use crate::error::SolidError;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

const OP: &str = "curve::straight_offset";

/// The most geodesic lengths the guess tries at one station.
const MAX_SEARCH: usize = 64;
/// The most Newton steps of the polish.
const MAX_POLISH: usize = 32;

/// The part of the settling a polish step past a side comes down to before its point is said to be
/// off the faces: the point is that near then, not only within the settling.
const STILL: f64 = 1e-3;

/// How an offset's distance is measured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Measure {
    /// Along the surface: the length of the geodesic leaving the curve square to it.
    #[default]
    Surface,
    /// In a straight line: the radius of the tube about the curve the offset lies on.
    Straight,
}

fn invalid(reason: &'static str) -> GeodesicError {
    GeodesicError::Kernel(SolidError::invalid_input(OP, reason))
}

/// The refusal of a station whose straight distance from the curve stops growing short of the
/// distance along the straightest path on the face leaving the curve square to it (or whose
/// point there the tube about the curve only grazes): what is checked, not that the face has no
/// such point farther on.
fn no_reach() -> GeodesicError {
    invalid(
        "the offset finds no point that far in a straight line: along the straightest path on the face leaving the curve, the face turns back before the straight distance reaches it",
    )
}

/// The refusal of a station whose point lies off the faces: the surface measure's own, so a caller
/// cuts the offset there as it cuts a geodesic leaving.
fn leaves() -> GeodesicError {
    GeodesicError::Overrun(Overrun::Leaves)
}

/// The search or the polish not settled in `steps`.
fn unsettled(steps: usize) -> GeodesicError {
    GeodesicError::Kernel(SolidError::NotConverged {
        operation: OP,
        iterations: u32::try_from(steps).unwrap_or(u32::MAX),
    })
}

/// A surface's point and derivatives at one `(u, v)`.
struct Partials {
    s: Point3,
    su: Vec3,
    sv: Vec3,
    suv: Vec3,
}

/// The point and the derivatives `S_u`, `S_v` and `S_uv` of `surface` at `uv`, read as the geodesics
/// read them (`Surface::evaluate` from the left, no tangent made up where one is zero): the drops'
/// `(u, v)` and the Newton steps' then agree with the shot the guess came from.
fn partials(k: &Kernel, surface: &Surface, uv: Point2) -> Result<Partials> {
    let d = surface
        .evaluate(
            k,
            uv,
            1,
            1,
            EvaluateFlags {
                non_zero_tangents: false,
                ..EvaluateFlags::default()
            },
        )
        .map_err(GeodesicError::Kernel)?;
    let at = |i: usize, j: usize| -> Result<Vec3> {
        d.get(i)
            .and_then(|r| r.get(j))
            .copied()
            .ok_or_else(|| invalid("a surface's derivatives"))
    };
    Ok(Partials {
        s: at(0, 0)?,
        su: at(1, 0)?,
        sv: at(0, 1)?,
        suv: at(1, 1)?,
    })
}

/// One shot of a station's geodesic: as long as asked, or as far as the faces go.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shot {
    /// Its end, on the faces.
    pub end: Point3,
    /// The curve's direction carried to it.
    pub carried: Vec3,
    /// The face it ends on (into the caller's faces).
    pub face: usize,
    /// Where the faces ended before the length asked did: its unit direction there, off them.
    pub off: Option<Vec3>,
}

/// A place on a face's surface, or on what carries it on past its parameter box (module notes).
struct Place {
    /// Its `(u, v)`, past the box too (wrapped across a periodic seam).
    uv: Point2,
    point: Point3,
    su: Vec3,
    sv: Vec3,
    /// The surface's own point at the box's nearest `(u, v)`: `point` itself in the box.
    side: Point3,
    /// How far `point` is from it.
    out: f64,
    /// Whether the geodesics read `uv` as in the box ([`Extent2d::contains_periodic_point`]).
    inside: bool,
}

impl Place {
    /// Whether it lies past the box: by more than `settle`, or than the geodesics read as in it.
    fn past(&self, settle: f64) -> bool {
        self.out > settle || !self.inside
    }
}

/// The faces a station's point may lie on: each a surface and its parameter box, which faces
/// each is joined to (indices into `surfaces`), and whether a point lies on a face within its
/// trims.
pub(crate) struct Faces<'a> {
    k: &'a Kernel,
    surfaces: &'a [(&'a Surface, Extent2d)],
    joined: &'a [Vec<usize>],
    on_face: &'a dyn Fn(usize, Point3) -> bool,
    /// Each face's periods along u and v over its box (0: not periodic), read once.
    periods: Vec<(f64, f64)>,
}

impl<'a> Faces<'a> {
    /// The faces, with each one's periods read.
    ///
    /// # Errors
    /// Those of the periodicity checks.
    pub(crate) fn new(
        k: &'a Kernel,
        faces: &'a [(&'a Surface, Extent2d)],
        joined: &'a [Vec<usize>],
        on_face: &'a dyn Fn(usize, Point3) -> bool,
    ) -> Result<Self> {
        let mut periods = Vec::new();
        for &(surface, domain) in faces {
            let period = |along: SurfParamType| -> Result<f64> {
                let side = if along == SurfParamType::U {
                    domain.u_interval()
                } else {
                    domain.v_interval()
                };
                let periodic = surface.is_periodic(k, &domain, along);
                Ok(if periodic.map_err(GeodesicError::Kernel)? {
                    side.length()
                } else {
                    0.0
                })
            };
            periods.push((period(SurfParamType::U)?, period(SurfParamType::V)?));
        }
        Ok(Faces {
            k,
            surfaces: faces,
            joined,
            on_face,
            periods,
        })
    }
}

/// The faces ([`Faces::new`]) as the straight measure's polish reads them; none for the surface
/// measure.
///
/// # Errors
/// Those of [`Faces::new`].
pub(crate) fn straight_faces<'a>(
    k: &'a Kernel,
    faces: &'a [(&'a Surface, Extent2d)],
    joined: &'a [Vec<usize>],
    on_face: &'a dyn Fn(usize, Point3) -> bool,
    measure: Measure,
) -> Result<Option<Faces<'a>>> {
    match measure {
        Measure::Surface => Ok(None),
        Measure::Straight => Faces::new(k, faces, joined, on_face).map(Some),
    }
}

impl Faces<'_> {
    /// The place on face `i` at `uv`, on its surface or carried on past its box.
    fn at(&self, i: usize, uv: Point2) -> Result<Place> {
        let (Some(&(surface, domain)), Some(&(pu, pv))) =
            (self.surfaces.get(i), self.periods.get(i))
        else {
            return Err(invalid("a face of the offset"));
        };
        // the parameter and the box's nearest to it. A periodic one is taken into one period from
        // the box's start: a hair past the seam the surface reads as the seam itself and Newton
        // would stall
        let split = |x: f64, lo: f64, hi: f64, period: f64| {
            if period > 0.0 {
                let x = lo + (x - lo).rem_euclid(period);
                (x, x)
            } else {
                (x, x.max(lo).min(hi))
            }
        };
        let (u, u0) = split(uv.x, domain.min.x, domain.max.x, pu);
        let (v, v0) = split(uv.y, domain.min.y, domain.max.y, pv);
        let d = partials(self.k, surface, Point2::new(u0, v0))?;
        let (du, dv) = (u - u0, v - v0);
        let past = d.su * du + d.sv * dv + d.suv * (du * dv);
        Ok(Place {
            uv: Point2::new(u, v),
            point: d.s + past,
            su: d.su + d.suv * dv,
            sv: d.sv + d.suv * du,
            side: d.s,
            out: past.length(),
            inside: domain
                .contains_periodic_point(Point2::new(u, v), pu, pv, 0.0)
                .0,
        })
    }

    /// The nearest point of face `i`'s surface to `p` in its box, past its trims or not: its
    /// `(u, v)`, the point and how far it is; `None` where the drop finds none.
    fn nearest(&self, i: usize, p: Point3) -> Result<Option<(Point2, Point3, f64)>> {
        let Some(&(surface, domain)) = self.surfaces.get(i) else {
            return Ok(None);
        };
        let f = surface
            .drop_point::<NoObject>(self.k, p, &domain, &DropPointOptions::default())
            .map_err(GeodesicError::Kernel)?;
        if !f.success {
            return Ok(None);
        }
        let q = partials(self.k, surface, f.result_uv)?.s;
        Ok(Some((f.result_uv, q, f.gap)))
    }

    /// The face that takes the polish on from face `i`, where it is `past` a side of it, and the
    /// `(u, v)` there: one joined to it whose surface holds the side's point within `near`, as a
    /// geodesic goes on from there, and holds the place itself nearer than `i`'s does, within
    /// its trims. Nearer, for two faces on one surface with one box (a face split in two) are as
    /// far from it as each other, and neither goes on.
    fn onto(
        &self,
        i: usize,
        past: &Place,
        near: f64,
        settle: f64,
    ) -> Result<Option<(usize, Point2)>> {
        let own = self
            .nearest(i, past.point)?
            .map_or(past.out, |(_, _, gap)| gap);
        for &g in self.joined.get(i).into_iter().flatten() {
            let Some((uv, q, gap)) = self.nearest(g, past.point)? else {
                continue;
            };
            if gap < own - settle
                && (self.on_face)(g, q)
                && self
                    .nearest(g, past.side)?
                    .is_some_and(|(_, _, gap)| gap <= near)
            {
                return Ok(Some((g, uv)));
            }
        }
        Ok(None)
    }

    /// Whether the faces go on from face `i` at the side `past` lies past: a face joined to it holds
    /// the side's point within `near`, within its trims.
    fn go_on(&self, i: usize, past: &Place, near: f64) -> Result<bool> {
        for &g in self.joined.get(i).into_iter().flatten() {
            if self
                .nearest(g, past.side)?
                .is_some_and(|(_, q, gap)| gap <= near && (self.on_face)(g, q))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The point at station `t` of `curve`'s offset `distance` in a straight line on `faces` (module
/// notes), the curve's direction carried there and the face whose surface it lies on (into
/// `faces`; its trims are not read, as the surface measure does not read its geodesic's end
/// against them: the caller cuts). `shoot(s)` is the surface measure's geodesic
/// of length `s` from the station, on the offset's side, or as far as the faces go
/// ([`Shot`]). `settle`: how near the chord and the polish settle (a tenth of the tolerance).
///
/// # Errors
/// [`Overrun::Leaves`] for a point off the faces; `InvalidInput` for a curve with no tangent at
/// `t` or no point the distance away (the chord stops growing, the tube grazes the face);
/// `NotConverged` when the search or the polish does not settle; those of `shoot`, the evaluations
/// and the drops.
pub(crate) fn straight_end(
    faces: &Faces<'_>,
    curve: &Curve,
    t: f64,
    distance: f64,
    settle: f64,
    mut shoot: impl FnMut(f64) -> Result<Shot>,
) -> Result<(Point3, Vec3, usize)> {
    let k = faces.k;
    let c = curve
        .evaluate(k, t, 1, false, true)
        .map_err(GeodesicError::Kernel)?;
    let (Some(&p), Some(&d1)) = (c.first(), c.get(1)) else {
        return Err(invalid("a curve's derivatives"));
    };
    let tangent = d1
        .unitize()
        .map_err(|_| invalid("a curve with no tangent at a station"))?;
    let (shot, past) = chord_root(p, distance, settle, &mut shoot)?;
    let (q, face) = polish(faces, p, tangent, distance, settle, &shot, past)?;
    // the polish keeps to the guess's side: the tube meets the face behind the curve too
    if (q - p).dot(shot.end + past - p) <= 0.0 {
        return Err(no_reach());
    }
    Ok((q, shot.carried, face))
}

/// Along `shoot`'s geodesic, the shot of the first length whose chord from `p` is `distance`
/// within `settle` (module notes) and how far past its end that is: zero, or, where the
/// geodesic runs off the faces short of it, straight on from there.
fn chord_root(
    p: Point3,
    distance: f64,
    settle: f64,
    shoot: &mut impl FnMut(f64) -> Result<Shot>,
) -> Result<(Shot, Vec3)> {
    let d = distance;
    // from the end of a shot that ran off along `way`, its chord no longer than `d`, on to the
    // point of that line whose chord is `d`: `|r + x way| = d`, the root ahead
    let straight_on = |at: &Shot, way: Vec3| {
        let r = at.end - p;
        let along = r.dot(way);
        let short = (d * d - r.dot(r)).max(0.0);
        way * ((along * along + short).sqrt() - along).max(0.0)
    };
    let first = shoot(d)?;
    if let Some(way) = first.off {
        return Ok((first, straight_on(&first, way)));
    }
    let mut lo = (d, first.end.distance(p));
    if (lo.1 - d).abs() <= settle {
        return Ok((first, Vec3::ZERO));
    }
    // (length, chord) shot before `lo` while no length past the root is known
    let mut before: Option<(f64, f64)> = None;
    let mut hi: Option<(f64, f64)> = None;
    for i in 0..MAX_SEARCH {
        let safe = lo.0 + (d - lo.1);
        let s = match hi {
            // closed in: false position and halving in turn
            Some((sh, ch)) if i % 2 == 0 && ch > lo.1 => {
                lo.0 + (d - lo.1) * (sh - lo.0) / (ch - lo.1)
            }
            Some((sh, _)) => 0.5 * (lo.0 + sh),
            None => match before {
                Some((sb, cb)) if lo.1 > cb && lo.0 > sb => {
                    let slope = (lo.1 - cb) / (lo.0 - sb);
                    (lo.0 + (d - lo.1) / slope).max(safe)
                }
                _ => safe,
            },
        };
        // a secant step past the safe one that runs off the faces or past where the chord falls
        // is taken back: the safe step instead
        let secant = if hi.is_none() && s > safe {
            Some(shoot(s)?).filter(|a| a.off.is_none() && a.end.distance(p) >= lo.1)
        } else {
            None
        };
        let (s, at) = match secant {
            Some(at) => (s, at),
            None if hi.is_none() && s > safe => (safe, shoot(safe)?),
            None => (s, shoot(s)?),
        };
        // no length up to this one has the chord yet, so where the faces end before it does, the
        // chord is reached past them
        if let Some(way) = at.off {
            return Ok((at, straight_on(&at, way)));
        }
        let c = at.end.distance(p);
        if (c - d).abs() <= settle {
            return Ok((at, Vec3::ZERO));
        }
        if c > d {
            hi = Some((s, c));
        } else if hi.is_some() {
            // closing in: the low end moves up, its chord still short of the distance
            lo = (s, c);
        } else if c > lo.1 {
            before = Some(lo);
            lo = (s, c);
        } else {
            // the chord stopped growing short of the distance
            return Err(no_reach());
        }
    }
    Err(unsettled(MAX_SEARCH))
}

/// Newton's rule from `past` the end of `shot` for the point of `faces` at `distance` from `p` in
/// the plane through `p` square to `tangent` (module notes), and its face.
/// It stays on the surface the geodesic ended on until it runs out of that face's box, as the
/// geodesic does. Were it to move on wherever a joined face holds the point too, an offset would
/// run on past an edge its geodesics do not cross, for as far as the next face, tangent there,
/// lies within the settling of this one.
///
/// A point past a side the faces do not go on from is off them where the geodesics read it so
/// (`EFF_ZERO_DEG` in the parameter), not only past the settling: with a large tolerance an offset
/// would else run on by a tenth of it, its last station put back on the side and the fit bent there.
fn polish(
    faces: &Faces<'_>,
    p: Point3,
    tangent: Vec3,
    distance: f64,
    settle: f64,
    shot: &Shot,
    past: Vec3,
) -> Result<(Point3, usize)> {
    let near = 10.0 * settle;
    let mut face = shot.face;
    let (uv, _, _) = faces
        .nearest(face, shot.end)?
        .filter(|&(_, _, gap)| gap <= near)
        .ok_or_else(leaves)?;
    let mut at = faces.at(face, uv)?;
    if past != Vec3::ZERO {
        // by the normal equations; a side with no tangent plane carries nothing on
        let (e, f, g) = (at.su.dot(at.su), at.su.dot(at.sv), at.sv.dot(at.sv));
        let det = e * g - f * f;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(det > 0.0) {
            return Err(leaves());
        }
        let (wu, wv) = (past.dot(at.su), past.dot(at.sv));
        let (du, dv) = ((g * wu - f * wv) / det, (e * wv - f * wu) / det);
        at = faces.at(face, Point2::new(at.uv.x + du, at.uv.y + dv))?;
    }
    for _ in 0..MAX_POLISH {
        // where it finds nothing past the side, the faces have no point either
        let none = || {
            if at.past(settle) {
                leaves()
            } else {
                no_reach()
            }
        };
        let r = at.point - p;
        let f1 = r.dot(r) - distance * distance;
        let f2 = r.dot(tangent);
        let (a, b) = (2.0 * r.dot(at.su), 2.0 * r.dot(at.sv));
        let (c, e) = (tangent.dot(at.su), tangent.dot(at.sv));
        let det = a * e - b * c;
        // the rows' sizes: a determinant this small against them is the tube grazing the face
        let scale = det::hypot(a, b) * det::hypot(c, e);
        if !(det.abs() > 1e-12 * scale && scale > 0.0) {
            return Err(none());
        }
        let du = -(f1 * e - b * f2) / det;
        let dv = -(a * f2 - c * f1) / det;
        // a step no longer than half the distance: Newton's from a far guess can jump
        let len = (at.su * du + at.sv * dv).length();
        let cut = if len > 0.5 * distance {
            0.5 * distance / len
        } else {
            1.0
        };
        let (du, dv) = (du * cut, dv * cut);
        if !(du.is_finite() && dv.is_finite()) {
            return Err(none());
        }
        let next = faces.at(face, Point2::new(at.uv.x + du, at.uv.y + dv))?;
        let step = len * cut;
        let settled = step <= settle;
        if next.out > settle {
            if let Some((g, w)) = faces.onto(face, &next, near, settle)? {
                (face, at) = (g, faces.at(g, w)?);
                continue;
            }
            if settled {
                return Err(leaves());
            }
        } else if settled && (next.inside || faces.go_on(face, &next, near)?) {
            // past the side by no more than the settling is the side's own point
            return Ok((next.side, face));
        } else if step <= settle * STILL {
            return Err(leaves());
        }
        at = next;
    }
    Err(if at.past(settle) {
        leaves()
    } else {
        unsettled(MAX_POLISH)
    })
}

#[cfg(test)]
mod tests;
