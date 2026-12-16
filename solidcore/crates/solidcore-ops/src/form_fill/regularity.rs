//! Conservative regularity certificate for a raw positive rational tensor cap.

/// Prove regular interiors and consistent native seam normals, permitting only
/// exactly qualified isolated zeros at the four original chart corners.
/// False or an error is a refusal; no sample-based fallback is performed.
pub fn certify(
    degree: [usize; 2],
    knots: [&[f64]; 2],
    size: [usize; 2],
    controls: &[[f64; 4]],
) -> solidcore::Result<bool> {
    solidcore::geom::form_fill::regularity::certify(degree, knots, size, controls)
}

/// Check a candidate fill surface with the modelling kernel before sewing.
pub fn valid_surface(surface: &solidcore_record::brep::Surface) -> bool {
    use crate::eval_surface::{ExactSurface, Form};
    use solidcore::geom::assert_array::ObjectKey;
    use solidcore::nurbs::b_spline_surface::BSplineSurface;
    use solidcore::nurbs::math::CPoint;
    use solidcore::nurbs::srf_basic::Surface as NurbSurface;
    use solidcore::surface::surface::Surface;
    use solidcore::Kernel;

    let Ok(eval) = ExactSurface::new(surface) else {
        return false;
    };
    let Form::Nurbs {
        degree: [du, dv],
        knots: [ku, kv],
        count: [nu, _],
        ctrl,
    } = eval.form()
    else {
        return false;
    };
    let points = (0..nu)
        .map(|i| {
            ctrl.iter()
                .skip(i)
                .step_by(nu)
                .map(|&[x, y, z, w]| CPoint::new(x, y, z, w))
                .collect()
        })
        .collect();
    NurbSurface::new(points, du, dv, ku.to_vec(), kv.to_vec()).is_ok_and(|net| {
        Surface::from(BSplineSurface::from_gw_nurb(&net))
            .assert_valid(&Kernel::default(), None, 0, ObjectKey(1))
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::brep::Surface;

    #[test]
    fn corrected_surface_check_detects_a_crease_at_an_internal_knot() {
        let panel = |height| Surface::Spline {
            u_knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: (0..3)
                .map(|i| {
                    let z = if i == 2 { height } else { 0.0 };
                    let x = f64::from(i) * 0.5;
                    vec![[x, 0.0, z], [x, 1.0, z]]
                })
                .collect(),
        };
        assert!(valid_surface(&panel(0.0)));
        assert!(!valid_surface(&panel(0.5)));
    }
}
