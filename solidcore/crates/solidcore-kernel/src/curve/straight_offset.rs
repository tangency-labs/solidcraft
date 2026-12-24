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
//! - The polish: Newton's rule on the face's `(u, v)` for `|S - P|^2 = d^2` and `(S - P) . T = 0`,
//!   its matrix `[2 (S - P) . S_u, 2 (S - P) . S_v; T . S_u, T . S_v]`, until a step moves the
//!   point less than the settling (a tenth of the tolerance). A step out of the face's parameter
//!   box (across a periodic seam it wraps) goes on to the face joined to it (the caller's
//!   adjacency) whose surface and trims hold the stepped point. Where none does, the step is
//!   held at the box's side once, as the point may lie short of it; the next step out leaves the
//!   faces. A singular matrix (the tube grazing the face) is no point there. On a plane, a cylinder from a ruling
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

/// The refusal of a polish that steps off the faces: the surface measure's own, so a caller cuts
/// the offset there as it cuts a geodesic leaving.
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

/// The point and first partial derivatives of `surface` at `uv`, read as the geodesics read them
/// (`Surface::evaluate` from the left, no tangent made up where one is zero): the drops' `(u, v)`
/// and the Newton steps' then agree with the shot the guess came from.
fn partials(k: &Kernel, surface: &Surface, uv: Point2) -> Result<(Point3, Vec3, Vec3)> {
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
    Ok((at(0, 0)?, at(1, 0)?, at(0, 1)?))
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
    /// `uv` in face `i`'s box, wrapped across a periodic seam; `None` outside it.
    fn inside(&self, i: usize, uv: Point2) -> Option<Point2> {
        let (&(_, domain), &(pu, pv)) = (self.surfaces.get(i)?, self.periods.get(i)?);
        // into one period from the box's start first: the box check keeps a value a hair past
        // the seam as it is, where the surface reads as the seam itself and Newton stalls
        let wrap = |x: f64, lo: f64, period: f64| {
            if period > 0.0 {
                lo + (x - lo).rem_euclid(period)
            } else {
                x
            }
        };
        let uv = Point2::new(wrap(uv.x, domain.min.x, pu), wrap(uv.y, domain.min.y, pv));
        let (inside, at) = domain.contains_periodic_point(uv, pu, pv, 0.0);
        inside.then_some(at)
    }

    /// `uv` moved to the nearest side of face `i`'s box where it is past one (along a periodic
    /// parameter, wrapped across the seam).
    fn held(&self, i: usize, uv: Point2) -> Option<Point2> {
        let (&(_, d), &(pu, pv)) = (self.surfaces.get(i)?, self.periods.get(i)?);
        let hold = |x: f64, lo: f64, hi: f64, period: f64| {
            if period > 0.0 {
                x
            } else {
                x.max(lo).min(hi)
            }
        };
        let (u, v) = (
            hold(uv.x, d.min.x, d.max.x, pu),
            hold(uv.y, d.min.y, d.max.y, pv),
        );
        self.inside(i, Point2::new(u, v))
    }

    /// The foot on face `i` of `p` when its surface holds `p` within `near`, past its trims or not,
    /// and the point there.
    fn foot(&self, i: usize, p: Point3, near: f64) -> Result<Option<(Point2, Point3)>> {
        let Some(&(surface, domain)) = self.surfaces.get(i) else {
            return Ok(None);
        };
        let f = surface
            .drop_point::<NoObject>(self.k, p, &domain, &DropPointOptions::default())
            .map_err(GeodesicError::Kernel)?;
        if !f.success || f.gap > near {
            return Ok(None);
        }
        let (q, _, _) = partials(self.k, surface, f.result_uv)?;
        Ok(Some((f.result_uv, q)))
    }
}

/// The point at station `t` of `curve`'s offset `distance` in a straight line on `faces` (module
/// notes), the curve's direction carried there and the face whose surface it lies on (into
/// `faces`; its trims are not read, as the surface measure does not read its geodesic's end
/// against them: the caller cuts). `shoot(s)` is the surface measure's geodesic
/// of length `s` from the station, on the offset's side: its end, the curve's direction carried
/// to it, and the face it ends on (into `faces`). `settle`: how near the chord and the polish
/// settle (a tenth of the tolerance).
///
/// # Errors
/// [`Overrun::Leaves`] for a polish off the faces; `InvalidInput` for a curve with no tangent at
/// `t` or no point the distance away (the chord stops growing, the tube grazes the face);
/// `NotConverged` when the search or the polish does not settle; those of `shoot`, the evaluations
/// and the drops.
pub(crate) fn straight_end(
    faces: &Faces<'_>,
    curve: &Curve,
    t: f64,
    distance: f64,
    settle: f64,
    mut shoot: impl FnMut(f64) -> Result<(Point3, Vec3, usize)>,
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
    let guess = chord_root(p, distance, settle, &mut shoot)?;
    let (q, face) = polish(faces, p, tangent, distance, settle, guess.0, guess.2)?;
    // the polish keeps to the guess's side: the tube meets the face behind the curve too
    if (q - p).dot(guess.0 - p) <= 0.0 {
        return Err(no_reach());
    }
    Ok((q, guess.1, face))
}

/// Along `shoot`'s geodesic, the end of the first length whose chord from `p` is `distance`
/// within `settle` (module notes): the end, the carried direction and the face.
fn chord_root(
    p: Point3,
    distance: f64,
    settle: f64,
    shoot: &mut impl FnMut(f64) -> Result<(Point3, Vec3, usize)>,
) -> Result<(Point3, Vec3, usize)> {
    let d = distance;
    let first = shoot(d)?;
    let mut lo = (d, first.0.distance(p));
    if (lo.1 - d).abs() <= settle {
        return Ok(first);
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
            match shoot(s) {
                Ok(a) => Some(a).filter(|a| a.0.distance(p) >= lo.1),
                Err(e) if e.is_leaving() => None,
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        let (s, at) = match secant {
            Some(at) => (s, at),
            None if hi.is_none() && s > safe => (safe, shoot(safe)?),
            None => (s, shoot(s)?),
        };
        let c = at.0.distance(p);
        if (c - d).abs() <= settle {
            return Ok(at);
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

/// Newton's rule from `start`, a geodesic's end on face `face`, for the point of `faces` at
/// `distance` from `p` in the plane through `p` square to `tangent` (module notes), and its face.
/// It stays on the surface the geodesic ended on until it runs out of that face's box, as the
/// geodesic does. Were it to move on wherever a joined face holds the point too, an offset would
/// run on past an edge its geodesics do not cross, for as far as the next face, tangent there,
/// lies within the settling of this one.
fn polish(
    faces: &Faces<'_>,
    p: Point3,
    tangent: Vec3,
    distance: f64,
    settle: f64,
    start: Point3,
    face: usize,
) -> Result<(Point3, usize)> {
    let k = faces.k;
    let near = 10.0 * settle;
    let mut face = face;
    let (mut uv, _) = faces.foot(face, start, near)?.ok_or_else(leaves)?;
    // whether a step past the faces' outline has been held at the box's side
    let mut held = false;
    for _ in 0..MAX_POLISH {
        let &(surface, _) = faces.surfaces.get(face).ok_or_else(leaves)?;
        let (s, su, sv) = partials(k, surface, uv)?;
        let r = s - p;
        let f1 = r.dot(r) - distance * distance;
        let f2 = r.dot(tangent);
        let (a, b) = (2.0 * r.dot(su), 2.0 * r.dot(sv));
        let (c, e) = (tangent.dot(su), tangent.dot(sv));
        let det = a * e - b * c;
        // the rows' sizes: a determinant this small against them is the tube grazing the face
        let scale = det::hypot(a, b) * det::hypot(c, e);
        if !(det.abs() > 1e-12 * scale && scale > 0.0) {
            return Err(no_reach());
        }
        let du = -(f1 * e - b * f2) / det;
        let dv = -(a * f2 - c * f1) / det;
        let step = su * du + sv * dv;
        // a step no longer than half the distance: Newton's from a far guess can jump
        let len = step.length();
        let cut = if len > 0.5 * distance {
            0.5 * distance / len
        } else {
            1.0
        };
        let (du, dv, step) = (du * cut, dv * cut, step * cut);
        if !(du.is_finite() && dv.is_finite()) {
            return Err(no_reach());
        }
        let next = Point2::new(uv.x + du, uv.y + dv);
        if let Some(w) = faces.inside(face, next) {
            uv = w;
        } else {
            // off the box: the joined face holding the stepped point goes on
            let x = s + step;
            let mut on = None;
            for &g in faces.joined.get(face).into_iter().flatten() {
                let foot = faces.foot(g, x, near.max(len * cut))?;
                if let Some((w, _)) = foot.filter(|&(_, q)| (faces.on_face)(g, q)) {
                    on = Some((g, w));
                    break;
                }
            }
            match on {
                Some((g, w)) => (face, uv) = (g, w),
                // the step may run past a point short of the side: on from the side, once (and a
                // settled step past it is the side's own point)
                None if !held || len * cut <= settle => {
                    held = true;
                    uv = faces.held(face, next).ok_or_else(leaves)?;
                }
                None => return Err(leaves()),
            }
        }
        if len * cut <= settle {
            let &(surface, _) = faces.surfaces.get(face).ok_or_else(leaves)?;
            let (q, _, _) = partials(k, surface, uv)?;
            return Ok((q, face));
        }
    }
    Err(unsettled(MAX_POLISH))
}

#[cfg(test)]
mod tests;
