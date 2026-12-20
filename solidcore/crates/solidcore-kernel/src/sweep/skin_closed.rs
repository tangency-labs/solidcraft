//! Not upstream: a skin that closes back onto its first section (tangency-labs/solidcraft#34056).
//!
//! The open skin interpolates each column of the compatible sections' control points across
//! the sections at chord-length parameters. A closed skin through sections `s_0 .. s_{n-1}`
//! interpolates the same columns *periodically*: with `t_0 = 0 < t_1 < ... < t_{n-1} < t_n = 1`
//! the chord-length parameters of the closed chain `s_0, .., s_{n-1}, s_0` (the open skin's rule,
//! [`interp_params`], with the closing step counted), each column is the cubic spline on the
//! breaks `t_0 .. t_n` that passes through its points at `t_0 .. t_{n-1}` and whose value, first
//! and second derivative at 1 are those at 0 (Schoenberg's periodic interpolation at the knots,
//! which odd degrees always solve: de Boor, A Practical Guide to Splines, ch. IV;
//! [`Interpolant::periodic`]). The skin is then C2 across every section and across the seam at
//! `s_0`: curvature-continuous all round, with no start and no end.
//!
//! The columns are interpolated in homogeneous coordinates, as the open skin interpolates them
//! (Piegl and Tiller, The NURBS Book, 10.3): sections with the same weights (circles) keep them
//! along the skin, since periodic interpolation of a constant is that constant. A net whose
//! interpolated weights are not all above 0 has no rational form and is refused.
//!
//! The spline is kept in the clamped form of its space, whose first and last control rows are
//! the seam's value: they are made the same row exactly, so the iso curves at both ends of the
//! skin are the same curve (the first section) and the faces' edges there stitch into one.

use crate::error::{sweep::SweepFailure, Result, SolidError};
use crate::geom::spline_space::{Interpolant, Space};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p1::create_nlib_curve;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_fit::p1::{DataDir, ParamMethod};
use crate::nurbs::crv_tool::p2::KnotMap;
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::srf_basic::Surface;
use crate::nurbs::srf_fit::interp_params;
use crate::sweep::skin_ends::prepared;

const OP: &str = "sweep::skin_closed::skinned_surface_closed";

/// The degree of a closed skin across its sections: cubic, the lowest odd degree that is
/// curvature-continuous (periodic interpolation at the knots is always solvable for odd
/// degrees).
pub const CLOSED_SKIN_DEGREE: usize = 3;

/// The fewest sections a closed skin takes: two sections close only onto themselves.
pub const CLOSED_SKIN_FEWEST_SECTIONS: usize = 3;

/// The skin through B-spline `cross_sections` that closes back onto the first one, periodic
/// across them (the module's construction), as [`BSplineSurface::create_skinned_surface`]'s
/// skin takes its sections (`SurfParamType::U` across them); with `want_maps` also where each
/// section's knots went in the skin's knots along the sections ([`KnotMap`], one per section).
///
/// # Errors
///
/// [`SweepFailure::LoftClosedSections`] for fewer than [`CLOSED_SKIN_FEWEST_SECTIONS`]
/// sections, [`SweepFailure::LoftClosedWeights`] for interpolated weights not all above 0;
/// those of the curves' conversion and compatibility, of the parameters (sections that
/// coincide) and of the interpolation.
pub(crate) fn skinned_surface_closed(
    cross_sections: &[BSplineCurve],
    want_maps: bool,
) -> Result<(BSplineSurface, Option<Vec<Option<KnotMap>>>)> {
    let sections = cross_sections.len();
    if sections < CLOSED_SKIN_FEWEST_SECTIONS {
        return Err(SolidError::sweep(
            OP,
            SweepFailure::LoftClosedSections { sections },
        ));
    }
    let mut curves: Vec<Curve> = cross_sections
        .iter()
        .map(create_nlib_curve)
        .collect::<Result<_>>()?;
    let mut maps: Option<Vec<Option<KnotMap>>> = want_maps.then(|| {
        curves
            .iter()
            .map(|c| Some(KnotMap::identity(c.knots())))
            .collect()
    });
    // (the open parameters are not used: the closed chain has its own)
    prepared(
        &mut curves,
        None,
        maps.as_deref_mut(),
        &mut Vec::new(),
        true,
    )?;
    let skin = closed_skin(&curves)?;
    Ok((BSplineSurface::from_gw_nurb(&skin), maps))
}

/// The closed skin through compatible `curves` (at least three): the module's construction.
fn closed_skin(curves: &[Curve]) -> Result<Surface> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let first = curves.first().ok_or_else(|| bad("no sections"))?;
    let (nc, pc, uc) = (first.n(), first.degree(), first.knots().to_vec());
    if curves
        .iter()
        .any(|c| c.n() != nc || c.cpts().len() != nc + 1)
    {
        return Err(bad("the sections are not compatible"));
    }
    let rational = first.is_rational();
    // The closed chain's chord-length parameters: the open rule over the sections and the first
    // again, so the closing step counts as the others do.
    let mut chain: Vec<Vec<CPoint>> = curves.iter().map(|c| c.cpts().to_vec()).collect();
    chain.push(first.cpts().to_vec());
    let breaks = interp_params(&chain, ParamMethod::ChordLength, DataDir::U)?;
    if breaks.len() != curves.len() + 1 || breaks.windows(2).any(|w| !matches!(w, [a, b] if b > a))
    {
        return Err(bad(
            "two neighbouring sections of the closed loft coincide: no parameter step between them",
        ));
    }
    let space = Space::with_breaks(CLOSED_SKIN_DEGREE, &breaks)?;
    let knots = space.knots().to_vec();
    let nodes = breaks.get(..curves.len()).unwrap_or_default().to_vec();
    let operator = Interpolant::periodic(space, nodes)?;
    let rows = operator.space().count();
    let mut net: Vec<Vec<CPoint>> = vec![Vec::new(); rows];
    for j in 0..=nc {
        let column: Vec<[f64; 4]> = curves
            .iter()
            .map(|c| {
                c.cpts()
                    .get(j)
                    .map(|p| [p.x, p.y, p.z, if rational { p.w } else { 1.0 }])
            })
            .collect::<Option<_>>()
            .ok_or_else(|| bad("the sections are not compatible"))?;
        let mut fitted = operator.fit(&column)?;
        // The clamped form's end rows are the seam's value, equal to rounding: made equal.
        let seam = fitted.first().copied();
        if let (Some(seam), Some(last)) = (seam, fitted.last_mut()) {
            *last = seam;
        }
        if fitted.len() != rows {
            return Err(bad(
                "the interpolation gave another number of control points",
            ));
        }
        for (row, [x, y, z, w]) in net.iter_mut().zip(fitted) {
            if rational && !(w > 0.0 && w.is_finite()) {
                return Err(SolidError::sweep(OP, SweepFailure::LoftClosedWeights));
            }
            row.push(CPoint {
                x,
                y,
                z,
                w: if rational { w } else { NOW },
            });
        }
    }
    let surface = Surface::new(net, CLOSED_SKIN_DEGREE, pc, knots, uc)?;
    surface.weights_are_valid()?;
    Ok(surface)
}
