//! CPU regression illustrating why finite sources need a refracted connector.
//! rustc --edition 2024 --test -O finite_transmission_boundary.rs
//! No claims for curved or arbitrary glass or for native GPU execution.
const HOST: &str = include_str!("../../../crates/gpu/src/wavefront/mod.rs");
const FILM: &str = include_str!("../../../crates/gpu/src/wavefront/film.rs");

/// Grazing-free analytic planar case: parallel slab, displacement along x
/// only. Solve conserved tangential optical momentum n*sin(theta) via a
/// monotonic inverse. Return both intersections (where the side wall test
/// must be applied) and residual at the actual finite source.
fn connection(lateral: f64, air: [f64; 2], slab: f64, ior: f64) -> ([f64; 2], f64) {
    assert!(lateral > 0.0 && air.into_iter().all(|z| z > 0.0) && slab > 0.0 && ior > 1.0);
    let tangent = |p: f64, n: f64| p / (n * n - p * p).sqrt();
    let endpoint = |p: f64| (air[0] + air[1]) * tangent(p, 1.0) + slab * tangent(p, ior);
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..55 {
        let middle = (lo + hi) * 0.5;
        if endpoint(middle) < lateral {
            lo = middle;
        } else {
            hi = middle;
        }
    }
    let p = (lo + hi) * 0.5;
    let entry = air[0] * tangent(p, 1.0);
    (
        [entry, entry + slab * tangent(p, ior)],
        endpoint(p) - lateral,
    )
}

#[test]
fn opaque_straight_segment_classifies_finite_slab_contact_incorrectly() {
    // At a matte receiver (0,0), a finite punctual source at (8,10),
    // polished front/back planes at z=2 and z=6. Limited support on the
    // left/right exposes the error without any multi-bounce ambiguity.
    let straight = [1.6, 4.8];
    let (refracted, endpoint_error) = connection(8.0, [2.0, 4.0], 4.0, 1.5);
    let pass = |x: [f64; 2], lo: f64, hi: f64| x[0] >= lo && x[1] <= hi;
    assert!(endpoint_error.abs() <= 4e-15);
    assert!(refracted[0] > straight[0] && refracted[1] < straight[1]);
    // The thin exclusion strip is safety margin, not floating-point noise.
    assert!(refracted[0] - straight[0] > 0.20);
    assert!(straight[1] - refracted[1] > 0.40);
    assert!(pass(refracted, 1.75, 4.6));
    assert!(!pass(straight, 1.75, 4.6));
    assert!(!pass(refracted, 2.2, 4.6));
    assert!(pass(straight, 1.0, 5.0));
    // With support beyond the actual refracted exit both approaches can
    // hit both faces, but their volume distances still differ.
    let actual_distance = 4.0_f64.hypot(refracted[1] - refracted[0]);
    let straight_distance = 4.0_f64.hypot(straight[1] - straight[0]);
    let transmission_ratio = (0.12 * (straight_distance - actual_distance)).exp();
    assert!(transmission_ratio > 1.04);
    println!(
        "straight {straight:?}; refracted {refracted:?}; Beer throughput ratio {transmission_ratio:.6}"
    );
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_ascii_whitespace()).collect()
}

#[test]
fn production_guard_separates_directional_compatibility_and_finite_fixture() {
    let source = compact(HOST);
    let camera = source.split_once("fncamera_window_at(").unwrap().1;
    assert!(camera.starts_with("request:"));
    for guard in [
        "if glass.iter().any(|g| g.straight_shadow) && (!studio.lights.is_empty() || !sun_rgb.iter().any(|c| *c > 0.0))",
        "straight_shadow: dielectric.shadow_transmission() && !finite_slab,",
        "let finite_slab = workload == Workload::FiniteSlabTransmission;",
        "let [g] = glass else { return Err(fail()); };",
        "if scene.meshes.len()!=2 || g.mesh || g.prism_planes.is_some() || studio.environment!=[0.;3]",
        "l.area_lights.iter().count()+l.punctual_lights.iter().count()",
        "certify_finite_slab_fixture(scene, request, &glass, &studio)?;",
        "certify_finite_slab_fixture(&scene, &request, &glass, &studio)?;",
    ] {
        assert!(
            source.contains(&compact(guard)),
            "missing host guard {guard}"
        );
    }
    assert!(
        compact(FILM).contains("camera_window("),
        "tiled camera pack changed"
    );
}
