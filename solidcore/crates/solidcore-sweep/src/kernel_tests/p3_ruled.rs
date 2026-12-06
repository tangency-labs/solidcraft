//! The tests of `primitive::primitive_creation::p3::ruled` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::kernel::Kernel;
use crate::math::Vec3;

/// An outward draft of a half disc (a line and an arc closing the loop) with
/// linear-extension corners and both caps is a closed solid with the opt-in:
/// each corner rules to its own joint (WR-402).
#[test]
fn issue_479_two_curve_loop_taper_is_closed() {
    use crate::geom::attribute::{AttributeStore, ObjectKey};
    use crate::mass::integrator::properties::{brep_volume, PropertyAttributes};
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::sweep::api_brep::create_taper_extrude;
    use crate::topology::brep::p2::is_manifold_solid;

    let line = Curve::from(
        create_line_segment(Vec3::new(-20.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)).unwrap(),
    );
    let arc = Curve::from(create_arc(Vec3::ZERO, 20.0, 0.0, 180.0).unwrap());
    let curves = [Some(&line), Some(&arc)];

    let mut k = Kernel::default();
    let mut solid = create_taper_extrude(&mut k, &curves, 10.0, -3.0, 3, false).unwrap();
    assert!(is_manifold_solid(&solid).unwrap());
    let store = AttributeStore::default();
    let key_of = |_| ObjectKey(0);
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let volume = brep_volume(&k, &mut solid, 1e-6, &attributes).unwrap();
    // pi (20 + t)^2 / 2 + 2 (20 + t) t integrated over the draft
    assert!((volume - 6555.9139).abs() < 1e-2, "volume {volume}");
}
