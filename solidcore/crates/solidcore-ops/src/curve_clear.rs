//! Whether curves keep clear of a surface, proved all along them: the kernel's
//! [`solidcore::query::curve_clear`] on record curves and a record surface. Ops checks the records
//! and converts; the kernel bounds.

use solidcore::blend::blend_corner::on_face::Clearance;
use solidcore::curve::from_parameters::{from_parameters, EdgeCurve};
use solidcore::geom::vector3d::Vec3;
use solidcore::query::curve_clear::clear_of_surface;
use solidcore_record::brep::{check_curve, check_interval, check_surface, Budget, Curve, Surface};

use crate::session::run;
use crate::{Error, Result};

/// Whether every point of `curves` (each over an interval of its own parameter) inside the box from
/// `within[0]` to `within[1]` is proved to be farther than `gap` from `surface`, which is held to `domain`
/// where it is a spline and counts whole where it is not ([`clear_of_surface`]). `Some(false)` where one
/// comes that near, or isn't proved not to within the kernel's budget. `None` where a curve has no
/// rational Bézier form to bound it by (a traced intersection curve), or the surface is a label or a
/// placed revolution.
///
/// # Errors
/// [`Error::Argument`] for a curve, an interval or a surface the record refuses, or a box or a gap that
/// is not finite, or a gap that is not positive; the kernel's status otherwise.
pub fn curves_clear_of_surface(
    curves: &[(Curve, [f64; 2])],
    surface: &Surface,
    domain: [[f64; 2]; 2],
    within: [[f64; 3]; 2],
    gap: f64,
) -> Result<Option<bool>> {
    if !(gap.is_finite() && gap > 0.0 && within.iter().flatten().all(|x| x.is_finite())) {
        return Err(Error::Argument);
    }
    if curves
        .iter()
        .any(|(c, _)| matches!(c, Curve::SurfaceIntersection { .. }))
    {
        return Ok(None);
    }
    // A label has no kernel surface of its own: its geometry is the face's spline.
    if matches!(surface, Surface::Blend { .. } | Surface::Sweep { .. }) {
        return Ok(None);
    }
    check_surface(surface, &mut Budget::input()).map_err(|_| Error::Argument)?;
    let surface = solidcore_convert::surface(surface).map_err(|_| Error::Argument)?;
    let curves = curves
        .iter()
        .map(|(c, over)| {
            check_curve(c, &mut Budget::input()).map_err(|_| Error::Argument)?;
            check_interval(over, c.natural()).map_err(|_| Error::Argument)?;
            let record = solidcore_convert::curve(c).map_err(|_| Error::Argument)?;
            Ok((record, *over))
        })
        .collect::<Result<Vec<_>>>()?;
    let within = within.map(|[x, y, z]| Vec3::new(x, y, z));
    run("curve_clear::curves_clear_of_surface", |kernel| {
        let curves = curves
            .iter()
            .map(|(record, over)| from_parameters(kernel, record, *over))
            .collect::<solidcore::Result<Vec<EdgeCurve>>>()?;
        let found = clear_of_surface(kernel, &curves, &surface, domain, &within, gap)?;
        Ok(found.map(|c| c == Clearance::Clear))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVEL: Surface = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    const BOX: [[f64; 3]; 2] = [[-10.0; 3], [10.0; 3]];
    /// A plane has no box of its own.
    const ALL: [[f64; 2]; 2] = [[f64::NEG_INFINITY, f64::INFINITY]; 2];

    fn line(from: f64, to: f64) -> (Curve, [f64; 2]) {
        let (start, end) = ([0.0, 0.0, from], [5.0, 0.0, to]);
        (Curve::Line { start, end }, [0.0, 1.0])
    }

    /// Over the plane z = 0: a line from z = 1 to 2 keeps clear, one from 1 to -2 crosses it; both
    /// together don't keep clear.
    #[test]
    fn a_line_through_a_plane_is_not_clear_of_it() {
        let ask = |c: &[_]| curves_clear_of_surface(c, &LEVEL, ALL, BOX, 1e-6).unwrap();
        assert_eq!(ask(&[line(1.0, 2.0)]), Some(true));
        assert_eq!(ask(&[line(1.0, -2.0)]), Some(false));
        assert_eq!(ask(&[line(1.0, 2.0), line(1.0, -2.0)]), Some(false));
        // Outside the box nothing is asked.
        assert_eq!(ask(&[line(-11.0, -12.0)]), Some(true));
    }

    #[test]
    fn a_gap_that_is_none_is_refused() {
        for gap in [0.0, f64::NAN] {
            let got = curves_clear_of_surface(&[line(1.0, 2.0)], &LEVEL, ALL, BOX, gap);
            assert!(matches!(got, Err(Error::Argument)));
        }
    }
}
