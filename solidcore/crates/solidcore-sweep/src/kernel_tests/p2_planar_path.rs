//! The tests of `primitive::primitive_creation::p2::planar_path` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::primitive::api_curves;
use crate::primitive::primitive_creation::p2::planar_path::profile_closes;

fn segment(a: [f64; 3], b: [f64; 3]) -> Curve {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Curve::from(
        api_curves::create_line_segment(Point3::new(ax, ay, az), Point3::new(bx, by, bz))
            .expect("segment"),
    )
}

/// An open profile wire asks for no caps (upstream always asks, and
/// its cap fails); a closed one still does, and the open profile sweeps to a sheet.
#[test]
fn issue_837_open_profile_sweeps_without_caps() {
    let open = [
        segment([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        segment([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]),
    ];
    let closed = [
        segment([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        segment([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]),
        segment([1.0, 1.0, 0.0], [0.0, 0.0, 0.0]),
    ];
    let mut k = Kernel::default();
    assert!(!profile_closes(&k, &open, 1e-6).unwrap());
    assert!(profile_closes(&k, &closed, 1e-6).unwrap());

    let path = segment([0.0, 0.0, 0.0], [0.0, 0.0, 5.0]);
    let sheet = crate::sweep::api_brep::create_sweep_along_planar_path(
        &mut k,
        &[&open[0], &open[1]],
        &[&path],
        false,
        3,
    )
    .unwrap();
    assert_eq!(sheet.face_list().len(), 2);
    assert!(!crate::topology::brep::p2::is_manifold_solid(&sheet).unwrap());
}
