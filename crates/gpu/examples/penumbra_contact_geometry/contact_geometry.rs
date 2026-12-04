//! Exact inter-body contact triage. Classification is a diagnostic,
//! not permission to render an overlapping pair or infer material priority.
use robust::{Coord, Coord3D, orient2d, orient3d};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::optical_boundary::forbidden_contact;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Contact {
    None,
    /// Relative interiors intersect; the planes are distinct.
    Transverse,
    /// A positive-area common patch of exactly coplanar triangles.
    CoplanarArea,
    /// Coplanar boundary contact without a common interior area.
    CoplanarBoundary,
    /// Real contact, but no certified interior crossing from these signs.
    BoundaryOrUnresolved,
}
fn xyz(p: Vec3) -> Coord3D<f64> {
    Coord3D {
        x: p.x,
        y: p.y,
        z: p.z,
    }
}
fn side(t: [Vec3; 3], p: Vec3) -> f64 {
    orient3d(xyz(t[0]), xyz(t[1]), xyz(t[2]), xyz(p))
}
fn opposite(a: f64, b: f64) -> bool {
    (a < 0. && b > 0.) || (a > 0. && b < 0.)
}
fn uniform(s: [f64; 3]) -> bool {
    s.into_iter().all(|v| v > 0.) || s.into_iter().all(|v| v < 0.)
}
pub(super) fn nondegenerate(t: [Vec3; 3]) -> bool {
    (0..3).any(|axis| {
        let project = |v: Vec3| match axis {
            0 => Coord { x: v.y, y: v.z },
            1 => Coord { x: v.z, y: v.x },
            _ => Coord { x: v.x, y: v.y },
        };
        let [a, b, c] = t.map(project);
        orient2d(a, b, c) != 0.0
    })
}
fn strict_inside(t: [Vec3; 3], p: Vec3) -> bool {
    for axis in 0..3 {
        let project = |p: Vec3| match axis {
            0 => Coord { x: p.y, y: p.z },
            1 => Coord { x: p.z, y: p.x },
            _ => Coord { x: p.x, y: p.y },
        };
        let [a, b, c] = t.map(project);
        let q = project(p);
        if orient2d(a, b, c) != 0. {
            return uniform([orient2d(a, b, q), orient2d(b, c, q), orient2d(c, a, q)]);
        }
    }
    false
}
fn coplanar_overlap_has_area(a: [Vec3; 3], b: [Vec3; 3]) -> bool {
    for axis in 0..3 {
        let project = |p: Vec3| match axis {
            0 => Coord { x: p.y, y: p.z },
            1 => Coord { x: p.z, y: p.x },
            _ => Coord { x: p.x, y: p.y },
        };
        let a = a.map(project);
        let b = b.map(project);
        if orient2d(a[0], a[1], a[2]) == 0. {
            continue;
        }
        // Strict separating-axis test with exact signs. An edge of either
        // triangle whose interior side excludes all opposing vertices
        // prevents overlap of the two relative interiors.
        return [(a, b), (b, a)].into_iter().all(|(t, u)| {
            let sign = orient2d(t[0], t[1], t[2]);
            sign != 0.
                && (0..3).all(|i| {
                    u.into_iter().any(|v| {
                        let w = orient2d(t[i], t[(i + 1) % 3], v);
                        w != 0. && w.is_sign_positive() == sign.is_sign_positive()
                    })
                })
        });
    }
    false
}

pub(super) fn classify(a: [Vec3; 3], b: [Vec3; 3]) -> Contact {
    let ab = a.map(|p| side(b, p));
    let ba = b.map(|p| side(a, p));
    if uniform(ab) || uniform(ba) {
        return Contact::None;
    }
    for (t, u, s) in [(a, b, ab), (b, a, ba)] {
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            if opposite(s[i], s[j]) {
                let p = t[i];
                let q = t[j];
                if uniform([
                    side([p, q, u[0]], u[1]),
                    side([p, q, u[1]], u[2]),
                    side([p, q, u[2]], u[0]),
                ]) {
                    return Contact::Transverse;
                }
                // A zero vertex may itself anchor a transverse interval
                // when the other two vertices are on opposite sides.
                let k = 3 - i - j;
                if s[k] == 0. && strict_inside(u, t[k]) {
                    return Contact::Transverse;
                }
            }
        }
    }
    if !forbidden_contact(a, b, false) {
        return Contact::None;
    }
    if ab == [0.; 3] && ba == [0.; 3] {
        if coplanar_overlap_has_area(a, b) {
            Contact::CoplanarArea
        } else {
            Contact::CoplanarBoundary
        }
    } else {
        Contact::BoundaryOrUnresolved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(t: [[f64; 3]; 3]) -> [Vec3; 3] {
        t.map(|[x, y, z]| Vec3::new(x, y, z))
    }
    #[test]
    fn separates_plane_and_boundary_contacts() {
        let a = v([[0., 0., 0.], [8., 0., 0.], [0., 8., 0.]]);
        let cases = [
            (
                v([[1., 1., -1.], [1., 1., 1.], [2., 2., 1.]]),
                Contact::Transverse,
            ),
            (
                v([[1., 1., 0.], [2., 2., -1.], [2., 3., 1.]]),
                Contact::Transverse,
            ),
            (
                v([[0., 0., 0.], [0., 0., 1.], [0., 1., 1.]]),
                Contact::BoundaryOrUnresolved,
            ),
            (
                v([[1., 1., 0.], [2., 1., 0.], [1., 2., 0.]]),
                Contact::CoplanarArea,
            ),
            (
                v([[1., 0., 0.], [2., 0., 0.], [1., -1., 0.]]),
                Contact::CoplanarBoundary,
            ),
            (v([[7., 7., 0.], [8., 7., 0.], [7., 8., 0.]]), Contact::None),
            (
                v([[7., 7., -1.], [7., 7., 1.], [2., 7., 1.]]),
                Contact::None,
            ),
        ];
        for (b, expected) in cases {
            for x in [a, [a[2], a[1], a[0]]] {
                for y in [b, [b[1], b[2], b[0]]] {
                    assert_eq!(classify(x, y), expected);
                    assert_eq!(classify(y, x), expected);
                    assert_eq!(forbidden_contact(x, y, false), expected != Contact::None);
                }
            }
        }
    }
    #[test]
    fn deterministic_integer_grid_checks_symmetry_and_contact_agreement() {
        let mut state = 0x9b6b5b140a918975_u64;
        let mut coordinate = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((state >> 32) % 23) as f64 - 11.0
        };
        let mut transverse = 0;
        for i in 0..4096 {
            let mut draw = || {
                v(std::array::from_fn(|_| {
                    std::array::from_fn(|k| {
                        let x = coordinate();
                        if i % 2 == 0 && k == 2 { 0.0 } else { x }
                    })
                }))
            };
            let a = draw();
            let b = draw();
            // The classifier expects nondegenerate boundary primitives.
            let good = |p: [Vec3; 3]| {
                (0..3).any(|axis| {
                    let project = |v: Vec3| match axis {
                        0 => Coord { x: v.y, y: v.z },
                        1 => Coord { x: v.z, y: v.x },
                        _ => Coord { x: v.x, y: v.y },
                    };
                    let [a, b, c] = p.map(project);
                    orient2d(a, b, c) != 0.0
                })
            };
            if !good(a) || !good(b) {
                continue;
            }
            let status = classify(a, b);
            if status == Contact::Transverse {
                transverse += 1;
            }
            assert_eq!(status, classify(b, a));
            assert_eq!(status != Contact::None, forbidden_contact(a, b, false));
            let exact_change = |t: [Vec3; 3]| {
                t.map(|p| Vec3::new(1024. + 2. * p.y, -256. + 4. * p.z, -32. + 0.5 * p.x))
            };
            assert_eq!(
                status,
                classify(exact_change(a), exact_change([b[2], b[1], b[0]]))
            );
        }
        assert!(transverse > 250);
    }

    #[test]
    fn microscopic_positive_gap_is_not_contact() {
        let a = v([[0., 0., 0.], [8., 0., 0.], [0., 8., 0.]]);
        let e = 2.0_f64.powi(-50);
        let b = v([[0., 0., e], [8., 0., 1.], [0., 8., 1.]]);
        assert_eq!(classify(a, b), Contact::None);
    }
}
