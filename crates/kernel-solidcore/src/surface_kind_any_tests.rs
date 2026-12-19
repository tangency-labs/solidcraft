//! `any_same_surface` against the scan the document's cut evaluation ran before (#27942): every
//! old face's surface asked of `same_surface`, a face with no analytic surface skipped. The
//! kernel's own tests (solidcore-kernel `query::same_surface`) prove the prefilter; these check
//! the surfaces reach it as `same_surface` reads them.

use solidcraft_geom::{Aabb3, UnitVec3};

use super::*;

fn old_scan(olds: &[Option<FaceSurface>], candidate: &FaceSurface, tol: f64, region: &Aabb3) -> bool {
    olds.iter().any(|o| o.as_ref().is_some_and(|o| same_surface(o, candidate, tol, region)))
}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn unit(x: f64, y: f64, z: f64) -> UnitVec3 {
    UnitVec3::new(v(x, y, z)).unwrap()
}

fn plane(n: UnitVec3, d: f64) -> FaceSurface {
    FaceSurface::Plane { normal: n, point: n.vec() * d }
}

#[test]
fn the_scan_of_a_bodys_surfaces_answers_as_before() {
    let (x, z, slant) = (unit(1.0, 0.0, 0.0), unit(0.0, 0.0, 1.0), unit(1.0, 1.0, 0.0));
    let tol = 1e-5;
    let olds = [
        Some(plane(z, 3.0)),
        None,
        Some(plane(x, -2.0)),
        Some(plane(slant, 1.0)),
        Some(FaceSurface::Cylinder { origin: v(0.0, 0.0, 0.0), axis: z, radius: 2.0 }),
        None,
        Some(FaceSurface::Cone { apex: v(0.0, 0.0, 0.0), axis: z, half_angle: 0.3 }),
        Some(FaceSurface::Sphere { center: v(1.0, 0.0, 0.0), radius: 2.0 }),
        Some(FaceSurface::Torus { center: v(0.0, 0.0, 0.0), axis: z, major: 3.0, minor: 1.0 }),
        Some(FaceSurface::Plane { normal: z, point: v(f64::NAN, 0.0, 0.0) }),
    ];
    let mut candidates = vec![
        plane(z, -3.0),
        FaceSurface::Plane { normal: -z, point: v(5.0, -1.0, 3.0) },
        FaceSurface::Cylinder { origin: v(0.0, 0.0, 7.0), axis: -z, radius: 2.0 },
        FaceSurface::Cone { apex: v(0.0, 0.0, 0.0), axis: z, half_angle: 0.0 },
        // a torus with no hole is the sphere of its tube
        FaceSurface::Torus { center: v(1.0, 0.0, 0.0), axis: x, major: 0.0, minor: 2.0 },
        FaceSurface::Sphere { center: v(0.0, f64::INFINITY, 0.0), radius: 1.0 },
    ];
    for d in [0.0, 0.5e-5, 1e-5, 2e-5, 1e-3] {
        for s in [-d, d] {
            candidates.push(plane(z, 3.0 + s));
            candidates.push(plane(slant, 1.0 + s));
            candidates.push(FaceSurface::Cylinder { origin: v(0.0, 0.0, 0.0), axis: z, radius: 2.0 + s });
            candidates.push(FaceSurface::Sphere { center: v(1.0, 0.0, 0.0), radius: 2.0 + s });
        }
    }
    let boxes = [
        Aabb3 { min: v(-10.0, -10.0, -10.0), max: v(10.0, 10.0, 10.0) },
        Aabb3 { min: v(-1e300, -1e300, -1e300), max: v(1e300, 1e300, 1e300) },
        Aabb3::EMPTY,
        Aabb3 { min: v(f64::NAN, 0.0, 0.0), max: v(1.0, 1.0, 1.0) },
    ];
    for region in &boxes {
        for tol in [tol, 0.0, f64::NAN, -1.0] {
            for c in &candidates {
                assert_eq!(any_same_surface(&olds, c, tol, region), old_scan(&olds, c, tol, region), "{c:?} tol {tol} {region:?}");
            }
        }
    }
    assert!(!any_same_surface(&[], &plane(z, 3.0), tol, &boxes[0]));
    assert!(!any_same_surface(&[None, None], &plane(z, 3.0), tol, &boxes[0]));
    assert!(any_same_surface(&olds, &plane(z, 3.0), tol, &boxes[0]), "the plane the body had");
}
