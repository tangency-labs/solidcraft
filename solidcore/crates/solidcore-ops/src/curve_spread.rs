//! How far curves stray from a chain of curves at the most, all along them: the kernel's
//! [`solidcore::query::curve_spread`] on record curves. Ops checks the records and converts; the
//! kernel measures and bounds.

use solidcore::curve::from_parameters::{from_parameters, EdgeCurve};
use solidcore::eval::Curve as KernelRecord;
use solidcore::geom::vector3d::Vec3;
use solidcore::kernel::Kernel;
use solidcore::query::curve_spread as k;
use solidcore_record::brep::{check_curve, check_interval, Budget, Curve};

use crate::session::run;
use crate::{Error, Result};

/// A record curve over an interval of its own parameter.
pub type Piece = (Curve, [f64; 2]);

/// A distance from a chain and the point it was measured at ([`k::Stray`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stray {
    /// The distance.
    pub distance: f64,
    /// The point of the measured curve.
    pub at: [f64; 3],
}

/// How far curves stray from a chain ([`k::Spread`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spread {
    /// The largest distance found beside the chain.
    pub beside: Option<Stray>,
    /// The largest run found past an end of an open chain.
    pub past: Option<Stray>,
    /// How much larger the true largest distance beside the chain can be.
    pub within: f64,
}

/// How a chain is read ([`k::Reading`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// Whether the chain closes on itself: it has no ends to run past.
    pub closed: bool,
    /// The unit direction the chain is swept along, where it is.
    pub sweep: Option<[f64; 3]>,
    /// A run past an end up to this is none, and no distance beside the chain either; one larger
    /// by no more than the curves are read off by counts as both.
    pub on: f64,
    /// How closely the largest distance is wanted.
    pub within: f64,
}

/// The largest distance of a point of `curves` from the chain `chain` (its curves end to end),
/// beside it and past its ends, bounded along the whole of each curve ([`k::spread`]). `None`
/// where a curve has no rational Bézier form to bound it by (a traced intersection curve), or the
/// chain has no length.
///
/// # Errors
/// [`Error::Argument`] for no curves, a curve or an interval the record refuses, or a direction or
/// a distance that is not finite; the kernel's status otherwise.
pub fn spread(curves: &[Piece], chain: &[Piece], how: &Reading) -> Result<Option<Spread>> {
    let finite = how.on.is_finite()
        && how.within.is_finite()
        && how.sweep.is_none_or(|d| d.iter().all(|x| x.is_finite()));
    if curves.is_empty() || chain.is_empty() || !finite {
        return Err(Error::Argument);
    }
    if curves.iter().chain(chain).any(traced) {
        return Ok(None);
    }
    let (curves, chain) = (records(curves)?, records(chain)?);
    let how = k::Reading {
        closed: how.closed,
        sweep: how.sweep.map(|[x, y, z]| Vec3::new(x, y, z)),
        on: how.on,
        within: how.within,
    };
    let stray = |s: k::Stray| Stray {
        distance: s.distance,
        at: [s.at.x, s.at.y, s.at.z],
    };
    run("curve_spread::spread", |kernel| {
        let (curves, chain) = (made(kernel, &curves)?, made(kernel, &chain)?);
        let found = k::spread(kernel, &curves, &chain, &how)?;
        Ok(found.map(|s| Spread {
            beside: s.beside.map(stray),
            past: s.past.map(stray),
            within: s.within,
        }))
    })
}

/// Whether the curves `curves` all lie apart from the closed curve `ring` (its curves end to end)
/// on the plane square to the unit `normal` that both lie on: neither comes within `on` of the
/// other or goes round any of it ([`solidcore::query::ring_apart`]). `None` as [`spread`]'s.
///
/// # Errors
/// As [`spread`]'s.
pub fn ring_apart(
    curves: &[Piece],
    ring: &[Piece],
    normal: [f64; 3],
    on: f64,
) -> Result<Option<bool>> {
    if curves.is_empty() || ring.is_empty() || !normal.iter().chain([&on]).all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    if curves.iter().chain(ring).any(traced) {
        return Ok(None);
    }
    let (curves, ring) = (records(curves)?, records(ring)?);
    let [x, y, z] = normal;
    run("curve_spread::ring_apart", |kernel| {
        let (curves, ring) = (made(kernel, &curves)?, made(kernel, &ring)?);
        solidcore::query::ring_apart::ring_apart(kernel, &curves, &ring, Vec3::new(x, y, z), on)
    })
}

/// Whether a curve is a traced intersection, which has no form to read it by.
fn traced((c, _): &Piece) -> bool {
    matches!(c, Curve::SurfaceIntersection { .. })
}

/// A checked record curve in the kernel's form, and its interval.
type Checked = (KernelRecord, [f64; 2]);

/// `pieces` checked, in the kernel's form.
fn records(pieces: &[Piece]) -> Result<Vec<Checked>> {
    pieces
        .iter()
        .map(|(c, over)| {
            check_curve(c, &mut Budget::input()).map_err(|_| Error::Argument)?;
            check_interval(over, c.natural()).map_err(|_| Error::Argument)?;
            let record = solidcore_convert::curve(c).map_err(|_| Error::Argument)?;
            Ok((record, *over))
        })
        .collect()
}

/// The kernel's curves of `pieces`.
fn made(kernel: &Kernel, pieces: &[Checked]) -> solidcore::Result<Vec<EdgeCurve>> {
    pieces
        .iter()
        .map(|(record, over)| from_parameters(kernel, record, *over))
        .collect()
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // closed-form oracles, not ops geometry
mod tests {
    use super::*;
    use solidcore::math::det;
    use solidcore_record::brep::Frame;
    use std::f64::consts::PI;

    const HOW: Reading = Reading {
        closed: false,
        sweep: Some([0.0, 0.0, 1.0]),
        on: 1e-5,
        within: 1e-7,
    };

    fn line(start: [f64; 3], end: [f64; 3]) -> Piece {
        (Curve::Line { start, end }, [0.0, 1.0])
    }

    /// The cubic y = x (3 - x) from x = 0 to 3, written as one Bézier piece, cut at a half and at
    /// a third of its parameter: one curve, so the two halves lie on the two parts of it.
    #[test]
    fn a_spline_in_other_pieces_lies_on_itself() {
        let spline = || Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: vec![
                [0.0, 0.0, 0.0],
                [1.0, 3.0, 0.0],
                [2.0, 3.0, 0.0],
                [3.0, 0.0, 0.0],
            ],
        };
        let halves = [(spline(), [0.0, 0.5]), (spline(), [0.5, 1.0])];
        let parts = [(spline(), [0.0, 0.3]), (spline(), [0.3, 1.0])];
        let s = spread(&halves, &parts, &HOW).unwrap().unwrap();
        assert!(s.beside.unwrap().distance + s.within < 3e-7, "{s:?}");
        assert!(s.past.is_none(), "{s:?}");
        // The chain's first part alone: the rest runs on past its end.
        let s = spread(&halves, &parts[..1], &HOW).unwrap().unwrap();
        assert!(s.past.unwrap().distance > 1.0, "{s:?}");
    }

    /// The quadratic rises from 9 to 11 over the chain's end, 1.001e-5 off its line where it starts
    /// and stops and 9.99e-6 at its middle, 10 up: inside the 1e-5 that count as over the end from
    /// 9.29 to 10.71 up. One chord is near enough to it, 1.001e-5 off all along: the height is found
    /// all the same.
    #[test]
    fn a_curve_that_bows_over_an_end_is_a_gap_beside() {
        let bow = Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![
                [0.0, 1.001e-5, 9.0],
                [0.0, 9.97e-6, 10.0],
                [0.0, 1.001e-5, 11.0],
            ],
        };
        let how = Reading {
            within: 1e-6,
            ..HOW
        };
        let chain = [line([0.0; 3], [1.0, 0.0, 0.0])];
        let s = spread(&[(bow, [0.0, 1.0])], &chain, &how).unwrap().unwrap();
        let beside = s.beside.unwrap().distance;
        assert!((10.707..=11.0 + 1e-9).contains(&beside), "{s:?}");
        assert!((s.past.unwrap().distance - 1.001e-5).abs() < 1e-12, "{s:?}");
    }

    /// The arc of radius 30 through 60 degrees, against its chord's line: at its middle it is
    /// 30 (1 - cos 30 deg) = 4.019238 from it. A quarter turn's rational pieces do not run at an
    /// even angle, and the arc ends where it is drawn to: nothing is past the chord's ends.
    #[test]
    fn an_arc_is_measured_over_its_own_angles() {
        let frame = Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let arc = Curve::Circle {
            frame,
            radius: 30.0,
        };
        let (from, to) = (PI / 9.0, PI / 9.0 + PI / 3.0);
        let p = |t: f64| [30.0 * det::cos(t), 30.0 * det::sin(t), 0.0];
        let s = spread(&[(arc, [from, to])], &[line(p(from), p(to))], &HOW)
            .unwrap()
            .unwrap();
        let want = 30.0 * (1.0 - det::cos(PI / 6.0));
        let beside = s.beside.unwrap().distance;
        assert!((beside - want).abs() < 1e-3 * want, "{s:?} vs {want}");
        assert!(s.past.is_none() && s.within < 1e-3 * want, "{s:?}");
    }

    #[test]
    fn nothing_to_measure_is_refused() {
        let one = [line([0.0; 3], [1.0, 0.0, 0.0])];
        assert!(matches!(spread(&[], &one, &HOW), Err(Error::Argument)));
        assert!(matches!(spread(&one, &[], &HOW), Err(Error::Argument)));
        let how = Reading {
            on: f64::NAN,
            ..HOW
        };
        assert!(matches!(spread(&one, &one, &how), Err(Error::Argument)));
    }
}
