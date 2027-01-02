//! A process's first kernel work runs with the kernel's fix set. One test only, in a file of its own: any test
//! before it in the same process may have named the fixes already.

use std::f64::consts::PI;

use solidcraft_kernel_api::profiles::{ProfileCurve, Profiles as _};
use solidcraft_kernel_solidcore::{FaceSurface, Solidcore, face_surface};

/// Half a disc of radius 4 swept 50 along z: its round side is the cylinder of radius 4.
#[test]
fn an_arc_swept_as_the_first_kernel_call_is_a_cylinder() {
    let half = [
        ProfileCurve::Line { start: [-4.0, 0.0, 0.0], end: [4.0, 0.0, 0.0] },
        ProfileCurve::Arc { center: [0.0; 3], axis: [0.0, 0.0, 1.0], reference: [1.0, 0.0, 0.0], radius: 4.0, start: 0.0, end: PI },
    ];
    let body = Solidcore.extrude_curves(&half, [0.0, 0.0, 1.0], 50.0, true).unwrap();
    let round = (0..body.face_count()).filter_map(|f| match face_surface(&body, f) {
        Some(FaceSurface::Cylinder { radius, .. }) => Some(radius),
        _ => None,
    });
    let round: Vec<f64> = round.collect();
    assert!(matches!(round[..], [r] if (r - 4.0).abs() < 1e-9), "{round:?}");
}
