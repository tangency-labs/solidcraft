//! One to four sides of a face matched at once to edge chains of other bodies' faces, the corners
//! included: the kernel's [`solidcore::nurbs::srf_match::sides`], given the records it reads.
//!
//! [`sides_patch`] gives the face on a polynomial net of its own, [`match_sides`] that sheet with
//! every side asked for on its target.

use std::cell::Cell;

use cad_geom::vec_geom::Vec3Geom;
use solidcore::nurbs::b_spline_surface::BSplineSurface;
pub use solidcore::nurbs::crv_basic::Boundary;
use solidcore::nurbs::srf_match::sides::{match_sides as kernel_match_sides, Carried, SideAsk};
pub use solidcore::nurbs::srf_match::sides::{
    CornerConflict, SideSeam, SidesLimits, SidesMatched, SidesRefused,
};
use solidcore::{SolidError, Vec3};
use solidcore_record::brep::{Brep, Curve};

use super::{clamped, face_sheet, kernel_surface, rebuild, untrimmed};
use crate::eval_curve::ExactCurve;
use crate::eval_surface::ExactSurface;
use crate::session::run;
use crate::surface::{record, sheet_starting};
use crate::{Error, Result};

/// The degree a face with no polynomial net of its own is refitted to, and the spans each way tried
/// one after another.
const REFIT_DEGREE: usize = 5;
const REFIT_SPANS: [usize; 5] = [1, 2, 4, 8, 16];

/// A side of a one-face sheet's parameter box and the chain it is matched to.
pub struct TargetSide<'a> {
    /// The side.
    pub side: Boundary,
    /// The order of contact, 0 (position) to 3 (change of curvature).
    pub order: usize,
    /// The chain's edges from end to end: each one's curve and its parameters where the chain
    /// enters and leaves it.
    pub chain: Vec<(&'a Curve, [f64; 2])>,
    /// The surface of the target's face beside the chain, on its own parameters.
    pub surface: &'a ExactSurface,
    /// Whether that face's boundary runs the chain's way, where the face is the only one there: a
    /// surface with a knot along the chain is then read on the face's side of it.
    pub runs_along: Option<bool>,
    /// Which way that face's boundary runs, as [`Self::runs_along`], where past the chain, or past
    /// some of its edges, nothing goes on smoothly from the face: a side that leaves over the face is
    /// then turned.
    pub ends_along: Option<bool>,
    /// How far the chain may lie off the surface.
    pub reach: f64,
}

/// The unit direction from `from` to `to`; `None` where the two are one point.
#[must_use]
pub fn way(
    from: solidcore_record::Vec3,
    to: solidcore_record::Vec3,
) -> Option<solidcore_record::Vec3> {
    (to - from).normalized().filter(|way| way.is_finite())
}

/// Face `face` of `body` as a sheet of its own on a clamped, polynomial B-spline surface over its
/// whole parameter box, and how far that is from the face: 0 for a plane with three or four edges
/// and for a face on such a surface already, and at most `tol` for the others, whose exact form is
/// refitted ([`rebuild`]).
///
/// # Errors
/// [`Error::Unsupported`] for a face that is not its surface's whole box, has holes, or is of a
/// kind with no exact form; [`Error::PastTolerance`] with the nearest refit's distance when none is
/// within `tol`; the kernel's status otherwise.
pub fn sides_patch(body: &Brep, face: usize, tol: f64) -> Result<(Brep, f64)> {
    let sheet = face_sheet(body, face)?;
    let polynomial = {
        let ((u, v), net) = untrimmed(&sheet)?;
        let plain = !net.is_rational();
        let surface = kernel_surface(u, v, net)?;
        plain && clamped(u, surface.p()) && clamped(v, surface.q())
    };
    if polynomial {
        return Ok((sheet, 0.0));
    }
    let mut nearest: Option<f64> = None;
    for spans in REFIT_SPANS {
        match rebuild(&sheet, REFIT_DEGREE, REFIT_DEGREE, spans, spans, tol) {
            Err(Error::PastTolerance { bound }) => {
                nearest = Some(nearest.map_or(bound, |n: f64| n.min(bound)));
            }
            made => return made,
        }
    }
    Err(nearest.map_or(Error::Argument, |bound| Error::PastTolerance { bound }))
}

/// What the kernel made of several sides: the sheet, and its findings on it.
pub struct SidesMade {
    /// The matched face, a sheet over its whole box.
    pub sheet: Brep,
    /// The surface, the seams as measured, the corners where the targets disagree and whether the
    /// surface folds.
    pub matched: SidesMatched,
}

/// `sheet` (one untrimmed face on a polynomial net, [`sides_patch`]) with each of `sides` on its
/// chain at its order, all together; or why no surface meets them together.
///
/// # Errors
/// As [`super::control_net`]; [`Error::Unsupported`] with the kernel's reason for a target that
/// cannot be read along its chain and the other input it refuses (no side or more than four, an
/// order past 3, a limit that is not positive); the kernel's status otherwise.
pub fn match_sides(
    sheet: &Brep,
    sides: &[TargetSide<'_>],
    limits: &SidesLimits,
) -> Result<std::result::Result<SidesMade, SidesRefused>> {
    let ((u, v), net) = untrimmed(sheet)?;
    let surface = kernel_surface(u, v, net)?;
    let read = sides.iter().map(Read::of).collect::<Result<Vec<_>>>()?;
    let curves: Vec<Vec<_>> = read
        .iter()
        .map(|r| {
            let one = |(curve, range): &(ExactCurve, [f64; 2])| {
                let (curve, range) = (curve.clone(), *range);
                move |f: f64| curve.eval().interval_derivs(range, f)
            };
            r.curves.iter().map(one).collect()
        })
        .collect();
    let partials: Vec<_> = sides
        .iter()
        .map(|side| {
            let hint: Cell<Option<[f64; 2]>> = Cell::new(None);
            move |point: Vec3, run: Vec3, leave: Vec3| {
                let target = side.surface.eval();
                // From the place before, which keeps to one side of a closed surface's seam.
                let near = hint
                    .get()
                    .and_then(|h| target.project(point, Some(h), side.reach));
                let uv = near.or_else(|| target.project(point, None, side.reach))?;
                hint.set(Some(uv));
                let boundary = side.runs_along.map(|with| if with { run } else { -run });
                boundary
                    .and_then(|run| target.partials_kept(uv, run, leave))
                    .or_else(|| target.partials(uv[0], uv[1]))
            }
        })
        .collect();
    let asks: Vec<SideAsk<'_>> = sides
        .iter()
        .zip(&curves)
        .zip(&partials)
        .zip(read.iter())
        .map(|(((side, curves), partials), read)| SideAsk {
            side: side.side,
            order: side.order,
            chain: curves.iter().map(|c| c as _).collect(),
            partials,
            carried: read.carried.clone(),
            runs_along: side.ends_along,
        })
        .collect();
    let matched = run("surface_cvs::match_sides", |k| {
        let poll = || k.check_cancelled("surface_cvs::match_sides");
        Ok(match kernel_match_sides(&surface, &asks, limits, &poll) {
            Ok(made) => Ok(made),
            Err(SolidError::InvalidInput { reason, .. }) => Err(Error::Unsupported(reason)),
            Err(e) => return Err(e),
        })
    })??;
    let matched = match matched {
        Ok(matched) => matched,
        Err(refused) => return Ok(Err(refused)),
    };
    let sheet = record(run("surface_cvs::match_sides", |k| {
        sheet_starting(k, BSplineSurface::from_gw_nurb(&matched.surface), None)
    }))?;
    Ok(Ok(SidesMade { sheet, matched }))
}

/// A target's chain as the kernel's evaluators, and the knots it gives the matched side.
struct Read {
    curves: Vec<(ExactCurve, [f64; 2])>,
    carried: Option<Carried>,
}

impl Read {
    fn of(side: &TargetSide<'_>) -> Result<Self> {
        let curves = side
            .chain
            .iter()
            .map(|(curve, range)| Ok((ExactCurve::new(curve)?, *range)))
            .collect::<Result<Vec<_>>>()?;
        let carried = match side.chain.as_slice() {
            [(Curve::Line { .. }, range)] => Some(Carried::of(1, &[], *range)),
            [(Curve::Spline { knots, points }, range)] => knots
                .len()
                .checked_sub(points.len() + 1)
                .map(|degree| Carried::of(degree, knots, *range)),
            _ => None,
        };
        Ok(Self { curves, carried })
    }
}
