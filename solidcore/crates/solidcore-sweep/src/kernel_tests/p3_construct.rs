//! The tests of `primitive::primitive_creation::p3::construct` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::composite_curve::CompositeCurve;
use crate::curve::curve::Curve;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::b_spline_curve::p1::BSplineCurve;
use crate::primitive::primitive_creation::SweepOptions;

/// An annulus swept along a line and a tangent quarter arc gets its two caps
/// with the opt-in: each wall is two faces, one per path piece (WR-404).
#[test]
fn issue_411_holed_profile_sweeps_along_a_curved_path() {
    use crate::geom::attribute::{AttributeStore, ObjectKey};
    use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};
    use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
    use crate::primitive::api_curves::create_circle;
    use crate::sweep::api_brep::create_curve_sweep;

    let o = Vec3::new(0.0, 0.0, 0.0);
    let line = BSplineCurve::create_line_segment(3, o, Vec3::new(0.0, 0.0, 10.0)).unwrap();
    let arc = BSplineCurve::create_arc_from_points(
        Vec3::new(10.0, 0.0, 10.0),
        Vec3::new(0.0, 0.0, 10.0),
        Vec3::new(10.0, 0.0, 20.0),
        NurbCircleParam::Quadratic,
    )
    .unwrap();
    let k0 = Kernel::default();
    let mut built = CompositeCurve::build_composites_from_curves(
        &k0,
        vec![Curve::from(line), Curve::from(arc)],
        1e-6,
        0.0,
    )
    .unwrap();
    let path = Curve::from(built.composites[0].make_composite_nurb().unwrap());
    let outer = Curve::from(create_circle(o, 2.0).unwrap());
    let inner = Curve::from(create_circle(o, 1.0).unwrap());
    let options = SweepOptions {
        cap_ends: true,
        ..SweepOptions::default()
    };

    let store = AttributeStore::default();
    let key_of = |_| ObjectKey(0);
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let mut k = Kernel::default();
    let sweep = |k: &mut Kernel, profile: &[Option<&Curve>]| {
        let swept =
            create_curve_sweep(k, profile, Some(&path), None, None, Some(&options)).unwrap();
        assert_eq!(swept.start_faces.len(), 1);
        assert_eq!(swept.end_faces.len(), 1);
        assert!(crate::topology::brep::p2::is_manifold_solid(&swept.brep).unwrap());
        swept
    };
    let mut outer_solid = sweep(&mut k, &[Some(&outer)]).brep;
    let solid_outer = brep_volume(&k, &mut outer_solid, 1e-6, &attributes).unwrap();

    let mut pipe = sweep(&mut k, &[Some(&outer), Some(&inner)]);
    // each cap is the annulus: the outer loop and the hole
    for cap in [pipe.start_faces[0], pipe.end_faces[0]] {
        let loops = crate::topology::face::p2::loops(&pipe.brep, cap, false, None).unwrap();
        assert_eq!(loops.len(), 2);
    }
    // (the precise integration is not trusted to 1e-3 across this path's C1 joint,
    // tangency-labs/solidcore#384, so only the hole's removal is checked)
    let volume = brep_volume(&k, &mut pipe.brep, 1e-6, &attributes).unwrap();
    assert!(
        volume > 0.0 && volume < 0.9 * solid_outer,
        "volume {volume}, outer {solid_outer}"
    );
}
