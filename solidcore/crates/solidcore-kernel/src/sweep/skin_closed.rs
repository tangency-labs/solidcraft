//! Not upstream: a skin that closes back onto its first section (tangency-labs/solidcraft#34056).
//!
//! The open skin interpolates each column of the compatible sections' control points across
//! the sections at chord-length parameters. A closed skin through sections `s_0 .. s_{n-1}`
//! interpolates the same columns *periodically*: with `t_0 = 0 < t_1 < ... < t_{n-1} < t_n = 1`
//! the chord-length parameters of the closed chain `s_0, .., s_{n-1}, s_0` (the open skin's rule,
//! [`measured_params`], with the closing step counted), each column is the cubic spline on the
//! breaks `t_0 .. t_n` that passes through its points at `t_0 .. t_{n-1}` and whose value, first
//! and second derivative at 1 are those at 0 (Schoenberg's periodic interpolation at the knots,
//! which odd degrees always solve: de Boor, A Practical Guide to Splines, ch. IV;
//! [`Interpolant::periodic`]). The skin is then C2 across every section and across the seam at
//! `s_0`: curvature-continuous all round, with no start and no end.
//!
//! The steps between sections are always measured by points on them
//! ([`crate::sweep::skin_ends::SkinStarts::homogeneous_spacing`] has no effect here): there was no
//! closed skin before #33625, so there is no shape made with the older spacing to keep, and where
//! the sections lie does not change the skin. Two neighbours so near each other for the length of
//! the ring that the kernel would move the knot of one ([`knots_fixup_would_move`]) are refused: the
//! control points are solved for their own knots, and on others the skin misses that section and the
//! seam is no longer smooth.
//!
//! The sections are made compatible on the union of their knots, each the curve it was. Where two
//! of them have full breaks within a thousandth of the range of each other (a vertex, or the end of
//! an arc's quadratic, a hair round from the other sections'), those pair up at one parameter
//! first ([`share_full_breaks`]), as they do in the open skin without end
//! conditions; apart, each would crease the skin.
//!
//! The columns are interpolated in homogeneous coordinates, as the open skin interpolates them
//! (Piegl and Tiller, The NURBS Book, 10.3): sections with the same weights (circles) keep them
//! along the skin, since periodic interpolation of a constant is that constant. A net whose
//! interpolated weights are not all above 0 has no rational form and is refused.
//!
//! Between sections of very different size the spline can overshoot: the wall then runs through
//! itself, as an open skin's does (tangency-labs/solidcraft#38194). [`ring_walls`] tells, and
//! [`skinned_surface_closed_again`] makes the skin that takes its place, by the rule of
//! [`crate::sweep::skin_through_stack`] carried round the ring: cubic Hermite pieces, the first
//! section treated as every other. It is smooth to the first derivative across a section, not the
//! second. A ring's sections have no one direction to be spaced along, so they are spaced by the way
//! from middle to middle, and at each section the middle moves as on the periodic cubic spline
//! through the middles. About its middle each section is mixed with the next as in the stack.
//!
//! The spline is kept in the clamped form of its space, whose first and last control rows are
//! the seam's value: they are made the same row exactly, so the iso curves at both ends of the
//! skin are the same curve (the first section) and the faces' edges there stitch into one.

use crate::error::{sweep::SweepFailure, Result, SolidError};
use crate::geom::spline_space::{Interpolant, Space};
use crate::math::{Point3, Vec3, EFF_ZERO_PARAM};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p1::create_nlib_curve;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_tool::p2::{share_full_breaks, KnotMap};
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::nurbs_crv::knots_fixup_would_move;
use crate::nurbs::srf_basic::Surface;
#[cfg(doc)]
use crate::sweep::ring_walls::ring_walls;
use crate::sweep::skin_ends::{measured_params, prepared};
use crate::sweep::skin_through_stack::{
    hermite_skin, inner_slopes, rows_of, shares_of, steps_between, MappedSkin, Row,
};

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
/// sections, [`SweepFailure::LoftClosedSectionsTooNear`] for two that coincide or nearly do,
/// [`SweepFailure::LoftClosedWeights`] for interpolated weights not all above 0; those of the
/// curves' conversion and compatibility, of the parameters and of the interpolation.
pub(crate) fn skinned_surface_closed(
    cross_sections: &[BSplineCurve],
    want_maps: bool,
) -> Result<MappedSkin> {
    let (curves, maps) = compatible(cross_sections, want_maps)?;
    Ok((BSplineSurface::from_gw_nurb(&closed_skin(&curves)?), maps))
}

/// [`skinned_surface_closed`]'s skin made again so that it does not overshoot between sections of
/// very different size (the module's documentation). `ease` from 1 down to 0 scales how each
/// section already changes as the wall passes it; at 0 the whole wall moves there as the middle
/// does.
///
/// # Errors
///
/// As [`skinned_surface_closed`]; `InvalidInput` for two neighbouring sections about one middle.
pub(crate) fn skinned_surface_closed_again(
    cross_sections: &[BSplineCurve],
    ease: f64,
    want_maps: bool,
) -> Result<MappedSkin> {
    let (curves, maps) = compatible(cross_sections, want_maps)?;
    let skin = closed_skin_again(&curves, ease)?;
    Ok((BSplineSurface::keeping_knots(&skin), maps))
}

/// Compatible curves, and where each one's knots went.
type Compatible = (Vec<Curve>, Option<Vec<Option<KnotMap>>>);

/// The sections of a closed skin made compatible (the module's documentation).
fn compatible(cross_sections: &[BSplineCurve], want_maps: bool) -> Result<Compatible> {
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
    // Breaks of two sections a hair apart become one: the skin would have a crease at each.
    share_full_breaks(&mut curves, maps.as_deref_mut())?;
    // (the open parameters are not used: the closed chain has its own)
    prepared(
        &mut curves,
        None,
        maps.as_deref_mut(),
        &mut Vec::new(),
        true,
        false,
    )?;
    Ok((curves, maps))
}

/// `items` with the first again after the last.
fn closed_chain<T: Clone>(items: &[T]) -> Vec<T> {
    items.iter().chain(items.first()).cloned().collect()
}

/// `items` with the last again before the first.
fn from_the_last<T: Clone>(items: &[T]) -> Vec<T> {
    items.last().into_iter().chain(items).cloned().collect()
}

/// The middle of the closed polygon `points`: its centroid, or their mean where it has no area.
fn middle(points: &[(Vec3, f64)]) -> Point3 {
    let Some(&(o, _)) = points.first() else {
        return Vec3::ZERO;
    };
    let spokes = || points.iter().map(move |(p, _)| *p - o);
    let corners = || {
        spokes()
            .zip(spokes().skip(1))
            .map(|(a, b)| (a, b, a.cross(b)))
    };
    let area = corners().fold(Vec3::ZERO, |sum, (.., turn)| sum + turn);
    let reach = spokes().map(Vec3::length_squared).fold(0.0, f64::max);
    if let Some((size, normal)) = area.length_and_unit() {
        if size > 1e-9 * reach {
            let moment = corners().fold(Vec3::ZERO, |sum, (a, b, turn)| {
                sum + (a + b) * turn.dot(normal)
            });
            return o + moment * (1.0 / (3.0 * size));
        }
    }
    o + spokes().fold(Vec3::ZERO, |sum, d| sum + d) * (1.0 / points.len() as f64)
}

/// The closed skin of [`skinned_surface_closed_again`] through compatible `curves`.
fn closed_skin_again(curves: &[Curve], ease: f64) -> Result<Surface> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let first = curves.first().ok_or_else(|| bad("no sections"))?;
    if curves.iter().any(|c| c.cpts().len() != first.cpts().len()) {
        return Err(bad("the sections are not compatible"));
    }
    let rows = closed_chain(&rows_of(curves));
    let middles: Vec<Point3> = rows.iter().map(|row| middle(row)).collect();
    // The parameters: the way from middle to middle, 0 to 1.
    let mut far = 0.0;
    let mut ts = vec![0.0];
    for (a, b) in middles.iter().zip(middles.iter().skip(1)) {
        far += (*b - *a).length();
        ts.push(far);
    }
    for t in &mut ts {
        *t /= far;
    }
    let gaps: Vec<f64> = ts
        .iter()
        .zip(ts.iter().skip(1))
        .map(|(a, b)| b - a)
        .collect();
    if !gaps
        .iter()
        .all(|g| *g > 2.0 * EFF_ZERO_PARAM && g.is_finite())
    {
        return Err(bad(
            "two neighbouring sections of a closed loft about one middle",
        ));
    }
    // How the middles move at the sections.
    let way = Interpolant::periodic(
        Space::with_breaks(CLOSED_SKIN_DEGREE, &ts)?,
        ts.iter().copied().take(curves.len()).collect(),
    )?;
    let fitted = way.fit(middles.get(..curves.len()).unwrap_or_default())?;
    // How each section changes about its middle there: from the step that arrives and the one
    // that leaves.
    let about: Vec<Row> = rows
        .iter()
        .zip(&middles)
        .map(|(row, m)| row.iter().map(|(p, w)| (*p - *m, *w)).collect())
        .collect();
    let steps = from_the_last(&steps_between(&about, &gaps));
    let moves: Vec<f64> = steps
        .iter()
        .map(|step| step.iter().map(|(d, _)| d.length()).fold(0.0, f64::max))
        .collect();
    let slopes: Vec<Row> = inner_slopes(&steps, &shares_of(&moves))
        .into_iter()
        .zip(&ts)
        .map(|(row, t)| {
            let along = way.space().eval(&fitted, *t, 1)?;
            Ok(row
                .into_iter()
                .map(|(d, v)| (along + d * ease, v))
                .collect())
        })
        .collect::<Result<_>>()?;
    hermite_skin(
        &rows,
        &closed_chain(&slopes),
        &ts,
        (first.degree(), first.knots().to_vec()),
        first.is_rational(),
    )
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
    let mut chain = curves.to_vec();
    chain.push(first.clone());
    let breaks = measured_params(&chain)?;
    if breaks.len() != curves.len() + 1
        || breaks.windows(2).any(|w| !matches!(w, [a, b] if b > a))
        || knots_fixup_would_move(&breaks, EFF_ZERO_PARAM).is_some()
    {
        return Err(SolidError::sweep(
            OP,
            SweepFailure::LoftClosedSectionsTooNear,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::knots::Side;
    use crate::nurbs::nurbs_crv::crv_derivs_into;

    /// The circle of radius 5 at angle `turn` quarters round Z on a ring of radius 50, as four
    /// rational quadratics on `[0, 1]` that meet at `breaks`.
    fn circle(turn: usize, breaks: [f64; 3]) -> BSplineCurve {
        circle_moved(turn, breaks, 0.0)
    }

    /// [`circle`] moved by `by` on round the ring, square to its plane.
    fn circle_moved(turn: usize, breaks: [f64; 3], by: f64) -> BSplineCurve {
        let (c, s) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][turn % 4];
        let around = [
            (1.0, 0.0),
            (1.0, -1.0),
            (0.0, -1.0),
            (-1.0, -1.0),
            (-1.0, 0.0),
            (-1.0, 1.0),
            (0.0, 1.0),
            (1.0, 1.0),
            (1.0, 0.0),
        ];
        let net = around
            .iter()
            .enumerate()
            .map(|(i, (out, up))| {
                let w = if i % 2 == 0 {
                    1.0
                } else {
                    std::f64::consts::FRAC_1_SQRT_2
                };
                let rho = w * (50.0 + 5.0 * out);
                let on = w * by;
                CPoint::new(rho * c - on * s, rho * s + on * c, w * 5.0 * up, w)
            })
            .collect();
        let [a, b, d] = breaks;
        let knots = vec![0.0, 0.0, 0.0, a, a, b, b, d, d, 1.0, 1.0, 1.0];
        BSplineCurve::from_nurb(Curve::new(net, 2, knots).unwrap(), 3, false)
    }

    /// Two circles 1e-5 apart on a ring about 283 long, a step of 3.5e-8 of it: the skin passes through
    /// both, and leaves the first as fast as it comes back to it. 2e-6 apart the step is 7e-9, which
    /// the kernel would widen to 1.2e-8 after the control points were solved for it: the skin would
    /// miss the second circle by about 1e-6 and come back at 283 where it leaves at 165. Refused.
    #[test]
    fn sections_nearer_than_the_knots_can_be_are_refused() {
        let even = [0.25, 0.5, 0.75];
        let through = |by: f64| {
            let sections = [
                circle(0, even),
                circle_moved(0, even, by),
                circle(1, even),
                circle(2, even),
                circle(3, even),
            ];
            skinned_surface_closed(&sections, false).map(|(skin, _)| skin)
        };
        let skin = through(1e-5).unwrap();
        let net = skin.gw_nurb().unwrap();
        let across = net.u_knots().to_vec();
        let step = across[4];
        assert!(step > 3e-8 && step < 4e-8, "{step:e}");
        let rows = net.cpts();
        let second = create_nlib_curve(&circle_moved(0, even, 1e-5)).unwrap();
        for (j, want) in second.cpts().iter().enumerate() {
            let column = rows.iter().map(|row| row[j]).collect();
            let column = Curve::new(column, 3, across.clone()).unwrap();
            let at = |t: f64, side: Side| {
                let mut d = [Vec3::ZERO; 2];
                crv_derivs_into(&column, t, side, &mut d).unwrap();
                d
            };
            let want = Vec3::new(want.x, want.y, want.z) / want.w;
            let miss = (at(step, Side::Right)[0] - want).length();
            assert!(miss < 1e-10, "point {j}: {miss:e}");
            let (leaves, comes) = (at(0.0, Side::Right)[1], at(1.0, Side::Left)[1]);
            let turn = (leaves - comes).length() / comes.length();
            assert!(turn < 1e-6, "point {j}: {turn:e}");
        }
        let refused = through(2e-6).err();
        let why = refused.as_ref().and_then(SolidError::sweep_failure);
        assert_eq!(
            why,
            Some(&SweepFailure::LoftClosedSectionsTooNear),
            "{refused:?}"
        );
    }

    /// #34056: circles whose quarters end a hair apart make the skin of circles whose quarters
    /// end together: no span between the two ends, and every row of its net along the sections,
    /// a blend of all of them, runs straight on where its pieces meet. (With both breaks kept, a
    /// row jumped towards the odd section at each and turned by more than 80 degrees, however
    /// near they were.) The map of the odd section's knots says where its quarter went.
    #[test]
    fn breaks_a_hair_apart_do_not_crease_the_skin() {
        for by in [5e-8, -5e-8, 1e-6, -1e-5, 9e-4, -9e-4] {
            let even = [0.25, 0.5, 0.75];
            let odd = [0.25 + by, 0.5, 0.75];
            let sections = [
                circle(0, even),
                circle(1, odd),
                circle(2, even),
                circle(3, even),
            ];
            let (skin, maps) = skinned_surface_closed(&sections, true).unwrap();
            let net = skin.gw_nurb().unwrap();
            let knots = net.v_knots().to_vec();
            let quarter = 0.25_f64.min(0.25 + by);
            let mut distinct = knots.clone();
            distinct.dedup();
            assert_eq!(distinct, [0.0, quarter, 0.5, 0.75, 1.0], "{by:e}");
            let maps = maps.unwrap();
            assert_eq!(maps[0].as_ref().unwrap().get(0.25), Some(quarter));
            assert_eq!(maps[1].as_ref().unwrap().get(0.25 + by), Some(quarter));
            for (i, row) in net.cpts().into_iter().enumerate() {
                let row = Curve::new(row, 2, knots.clone()).unwrap();
                for at in [quarter, 0.5, 0.75] {
                    let along = |side: Side| {
                        let mut d = [Vec3::ZERO; 2];
                        crv_derivs_into(&row, at, side, &mut d).unwrap();
                        d[1] / d[1].length()
                    };
                    let turn = (along(Side::Left) - along(Side::Right)).length();
                    assert!(turn < 1e-9, "{by:e}: row {i} turns by {turn:e} at {at}");
                }
            }
        }
    }
}
