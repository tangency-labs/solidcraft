//! The tests of `surface::surface::p2` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::geom::attribute::AttributeStore;
use crate::geom::attribute::ObjectKey;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::brep_volume;
use crate::mass::integrator::properties::PropertyAttributes;
use crate::math::Point3;
use crate::math::Vec3;
use crate::primitive::api_curves::create_line_segment;
use crate::sweep::api_brep::create_linear_sweep;

/// A 10 x 6 plate with a triangular hole whose corner touches the outline at
/// (0, 3), extruded 2 up, is the plate less the hole with the opt-in (WR-405):
/// volume 2 (60 - 1), ten faces.
#[test]
fn issue_892_hole_touching_outline_is_one_loop() {
    let points = |p: &[(f64, f64)]| -> Vec<Curve> {
        p.iter()
            .zip(p.iter().cycle().skip(1))
            .map(|(&(ax, ay), &(bx, by))| {
                Curve::from(
                    create_line_segment(Point3::new(ax, ay, 0.0), Point3::new(bx, by, 0.0))
                        .unwrap(),
                )
            })
            .collect()
    };
    let mut curves = points(&[(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0), (0.0, 3.0)]);
    curves.extend(points(&[(0.0, 3.0), (2.0, 2.5), (2.0, 3.5)]));
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();

    let mut k = Kernel::default();
    // the plane's loops: the hole joined into the outline, one loop of 8 curves
    let plane =
        crate::surface::surface::Surface::create_plane_with_3d_curves(&k, &curves, 1e-6).unwrap();
    assert_eq!(
        (plane.outer_loop_counts.clone(), plane.loop_counts.clone()),
        (vec![1], vec![8])
    );
    let mut plate =
        create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 2.0, true).unwrap();
    let faces = crate::topology::brep::p1::faces(&plate, None)
        .unwrap()
        .len();
    assert_eq!(faces, 10);
    let store = AttributeStore::default();
    let key_of = |_| ObjectKey(0);
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let volume = brep_volume(&k, &mut plate, 1e-6, &attributes).unwrap();
    assert!((volume - 118.0).abs() < 1e-6, "volume {volume}");
}

/// The same 10 x 6 plate with the triangular hole whose corner touches the outline
/// at (0, 3), built through the public capped sweep (WR-405). Upstream's ordering (the
/// first end by index at the shared vertex) left the hole a second outer loop, and the
/// sweep built 12 faces with volume 122: both loops taken as material, the plate plus
/// the hole's prism (area 1, 2 long) instead of the plate less it. The loops go on
/// round the shared vertex (WR-591) and a touching loop is joined into its outline
/// (WR-405), so the sweep builds 10 faces and the closed-form volume
/// (60 - 1) * 2 = 118, the plate less the hole, and passes `check_brep` at `Level2`.
#[test]
fn issue_892_touching_hole_is_the_plate_less_the_hole() {
    // the plane's loop structure, the sweep's face count and volume, and the
    // whole-body check's failure lines
    fn measure() -> (Vec<usize>, Vec<usize>, usize, f64, Vec<String>) {
        let points = |p: &[(f64, f64)]| -> Vec<Curve> {
            p.iter()
                .zip(p.iter().cycle().skip(1))
                .map(|(&(ax, ay), &(bx, by))| {
                    Curve::from(
                        create_line_segment(Point3::new(ax, ay, 0.0), Point3::new(bx, by, 0.0))
                            .unwrap(),
                    )
                })
                .collect()
        };
        let mut curves = points(&[(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0), (0.0, 3.0)]);
        curves.extend(points(&[(0.0, 3.0), (2.0, 2.5), (2.0, 3.5)]));
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();

        let mut k = Kernel::default();
        let plane =
            crate::surface::surface::Surface::create_plane_with_3d_curves(&k, &curves, 1e-6)
                .unwrap();
        let mut plate =
            create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 2.0, true).unwrap();
        let faces = crate::topology::brep::p1::faces(&plate, None)
            .unwrap()
            .len();
        let store = AttributeStore::default();
        let key_of = |_| ObjectKey(0);
        let attributes = PropertyAttributes {
            store: &store,
            key_of: &key_of,
        };
        let volume = brep_volume(&k, &mut plate, 1e-6, &attributes).unwrap();
        let check = crate::topology::brep::validation::check_brep(
            &mut k,
            &mut plate,
            crate::topology::brep::validation::CheckLevel::Level2,
        )
        .unwrap();
        (
            plane.outer_loop_counts,
            plane.loop_counts,
            faces,
            volume,
            check.lines(),
        )
    }

    let (outer, loops, faces, volume, lines) = measure();
    assert_eq!((outer, loops), (vec![1], vec![8]));
    assert_eq!(faces, 10);
    assert!((volume - 118.0).abs() < 1e-6, "volume {volume}");
    assert!(lines.is_empty(), "{lines:?}");
}
