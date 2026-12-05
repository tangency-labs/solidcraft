//! A bounded exact-sign witness over retained coordinates, not a BSDF or an
//! authorization to put touching geometry into the active transport queue.
use super::{closed_mesh, scene_error};
use robust::{Coord3D, orient3d};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    job::{CancelToken, Result},
    optical_boundary::forbidden_contact,
};

const MAX_SUPPORT: usize = 64;
const MAX_FACE_PAIRS: usize = 1_000_000;
pub(super) type Facet = [[f64; 3]; 3];
type Point = [f64; 3];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Witness {
    pub straddling_facets: usize,
    pub coplanar_touch_facets: usize,
}

fn point(p: Point) -> Coord3D<f64> {
    Coord3D {
        x: p[0],
        y: p[1],
        z: p[2],
    }
}
fn vec(p: Point) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}
fn side(plane: Facet, p: Point) -> f64 {
    orient3d(point(plane[0]), point(plane[1]), point(plane[2]), point(p))
}
fn in_domain(p: &f64) -> bool {
    p.is_finite()
        && p.abs() <= 8192.0
        && (*p == 0.0 || p.abs() >= f64::from_bits((1023 - 128) << 52))
}

// TwoSum recovers the rounding residual. A rounded midpoint might
// fall off the represented edge and cannot serve as contact evidence.
fn exact_midpoint(a: Point, b: Point) -> Option<Point> {
    let mut midpoint = [0.; 3];
    for i in 0..3 {
        let sum = a[i] + b[i];
        let tail = sum - a[i];
        if (a[i] - (sum - tail)) + (b[i] - tail) != 0. {
            return None;
        }
        midpoint[i] = sum * 0.5;
        if !in_domain(&midpoint[i]) {
            return None;
        }
    }
    Some(midpoint)
}

pub(super) fn inspect(
    shell: &[Facet],
    support: &[Facet],
    cancel: &CancelToken,
) -> Result<Option<Witness>> {
    cancel.check()?;
    if !(4..=MAX_SUPPORT).contains(&support.len())
        || shell.is_empty()
        || shell.len() > MAX_FACE_PAIRS / support.len()
    {
        return Ok(None);
    }
    // The exact predicates have a bounded exponent domain. No tolerance
    // welding, bounding-box substitution or implicit change of winding.
    if !support.iter().flatten().flatten().all(in_domain) {
        return Err(scene_error("Penumbra convex contact predicate domain"));
    }
    let topology: Vec<_> = support.iter().map(|t| t.map(vec)).collect();
    closed_mesh::certify_small_contact_support(&topology, cancel)?;
    for &plane in support {
        cancel.check()?;
        let mut strict_interior = false;
        for &p in support.iter().flatten() {
            let sign = side(plane, p);
            if sign < 0.0 {
                return Err(scene_error(
                    "Penumbra convex contact needs outward supporting planes",
                ));
            }
            strict_interior |= sign > 0.0;
        }
        if !strict_interior {
            return Err(scene_error(
                "Penumbra convex contact needs a full-dimensional support",
            ));
        }
    }
    let mut witness = Witness::default();
    for &tri in shell {
        cancel.check()?;
        if !tri.iter().flatten().all(in_domain) {
            return Err(scene_error("Penumbra convex contact predicate domain"));
        }
        let mut strictly_inside = [true; 3];
        let mut strictly_outside = [false; 3];
        let mut coplanar_touch = false;
        let mut face_excludes_all = false;
        for &plane in support {
            let signs = tri.map(|p| side(plane, p));
            for i in 0..3 {
                strictly_inside[i] &= signs[i] > 0.0;
                strictly_outside[i] |= signs[i] < 0.0;
            }
            face_excludes_all |= signs.into_iter().all(|v| v <= 0.);
            if signs == [0.; 3] && !coplanar_touch {
                coplanar_touch = forbidden_contact(plane.map(vec), tri.map(vec), false);
            }
        }
        // A segment inside a facet from a strict interior to a strict
        // exterior point crosses the certified hull. This does NOT
        // identify an individual owner at an edge/corner intersection.
        let mut interior = strictly_inside.contains(&true);
        if !interior && !face_excludes_all && strictly_outside.contains(&true) {
            // Some triangles cut through the support with every vertex
            // outside. A representable edge midpoint can witness this;
            // failure to find one is deliberately inconclusive.
            interior = [(0, 1), (1, 2), (2, 0)].into_iter().any(|(i, j)| {
                exact_midpoint(tri[i], tri[j])
                    .is_some_and(|p| support.iter().all(|&plane| side(plane, p) > 0.))
            });
        }
        witness.straddling_facets += usize::from(interior && strictly_outside.contains(&true));
        witness.coplanar_touch_facets += usize::from(coplanar_touch);
    }
    Ok(Some(witness))
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_render::job::ErrorCode;

    fn tetra() -> [Facet; 4] {
        let v = [[0., 0., 0.], [8., 0., 0.], [0., 8., 0.], [0., 0., 8.]];
        [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]].map(|t| t.map(|i| v[i]))
    }

    #[test]
    fn exact_crossing_survives_order_and_non_axis_aligned_support() {
        let c = CancelToken::default();
        let support = tetra();
        let cross = [[[1., 1., 1.], [-1., 1., 1.], [1., 2., 1.]]];
        let wanted = Some(Witness {
            straddling_facets: 1,
            coplanar_touch_facets: 0,
        });
        assert_eq!(inspect(&cross, &support, &c).unwrap(), wanted);
        // An exact scaled rotation around Z, followed by translation.
        let transform = |[x, y, z]: Point| {
            [
                3. * x - 4. * y + 256.,
                4. * x + 3. * y - 180.,
                5. * z + 128.,
            ]
        };
        let mut moved = support.map(|t| t.map(transform));
        moved.reverse();
        assert_eq!(
            inspect(&cross.map(|t| t.map(transform)), &moved, &c).unwrap(),
            wanted
        );
    }

    #[test]
    fn coplanar_adjacent_and_grazing_are_not_transverse() {
        let c = CancelToken::default();
        let support = tetra();
        let shared = [[[1., 1., 0.], [2., 1., 0.], [1., 2., 0.]]];
        let same_plane_disjoint = [[[9., 9., 0.], [10., 9., 0.], [9., 10., 0.]]];
        let graze = [[[0., 1., 1.], [-1., 1., 1.], [0., 2., 1.]]];
        assert_eq!(
            inspect(&shared, &support, &c).unwrap(),
            Some(Witness {
                straddling_facets: 0,
                coplanar_touch_facets: 1
            })
        );
        for t in [same_plane_disjoint, graze] {
            assert_eq!(inspect(&t, &support, &c).unwrap(), Some(Witness::default()));
        }
    }

    #[test]
    fn rejects_open_reversed_out_of_domain_and_cancelled() {
        let c = CancelToken::default();
        let support = tetra();
        let cross = [[[1., 1., 1.], [-1., 1., 1.], [1., 2., 1.]]];
        assert_eq!(inspect(&cross, &support[..3], &c).unwrap(), None);
        let mut broken = support;
        broken[0].swap(1, 2);
        assert!(inspect(&cross, &broken, &c).is_err());
        let bad = cross.map(|t| {
            t.map(|mut p| {
                p[0] = 9000.;
                p
            })
        });
        assert!(inspect(&bad, &support, &c).is_err());
        c.cancel();
        assert_eq!(
            inspect(&cross, &support, &c).unwrap_err().code,
            ErrorCode::Cancelled
        );
    }

    #[test]
    fn exact_edge_witness_finds_crossings_with_all_vertices_outside() {
        let c = CancelToken::default();
        let support = tetra();
        let crossed = [[[-1., 1., 1.], [9., 1., 1.], [0., 10., 1.]]];
        assert_eq!(
            inspect(&crossed, &support, &c)
                .unwrap()
                .unwrap()
                .straddling_facets,
            1
        );
        assert!(exact_midpoint([1., 1., 1.], [2f64.powi(-60), 1., 1.]).is_none());
        assert_eq!(
            exact_midpoint([-1., 1., 1.], [9., 1., 1.]),
            Some([4., 1., 1.])
        );
    }

    #[test]
    fn strict_signs_distinguish_interior_and_exterior_below_clearance_margin() {
        let c = CancelToken::default();
        let support = tetra();
        for d in [2f64.powi(-20), 2f64.powi(-60), 2f64.powi(-120)] {
            let cross = [[[d, 1., 1.], [-d, 2., 1.], [d, 3., 1.]]];
            assert_eq!(
                inspect(&cross, &support, &c)
                    .unwrap()
                    .unwrap()
                    .straddling_facets,
                1
            );
            let touching = [[[0., 1., 1.], [-d, 2., 1.], [0., 3., 1.]]];
            assert_eq!(
                inspect(&touching, &support, &c)
                    .unwrap()
                    .unwrap()
                    .straddling_facets,
                0
            );
        }
    }
}
