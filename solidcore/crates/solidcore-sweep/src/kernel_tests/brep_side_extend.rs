//! The tests of `topology::brep::side_extend` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::error::SolidError;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::primitive::api_curves::create_arc;
use crate::primitive::api_curves::create_line_segment;
use crate::surface::extend::Continuity;
use crate::sweep::api_surfaces::create_skin_primitive;
use crate::topology::brep::p1::edges as brep_edges;
use crate::topology::brep::p1::faces as brep_faces;
use crate::topology::brep::side_extend::extended_side;
use crate::topology::brep::side_extend::faces_of;
use crate::topology::brep::side_extend::is_plane;
use crate::topology::brep::side_extend::on_edge;
use crate::topology::Brep;
use crate::topology::EdgeId;

const W: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// The arch on legs: at z = 0 and z = 10 the leg from (5, -5) up to (5, 0), the half circle
/// of radius 5 about the origin over to (-5, 0), the leg down to (-5, -5); skinned, its legs
/// planes and its top a B-spline.
fn legs_arch(k: &mut Kernel) -> Brep {
    let section = |z: f64| -> Vec<Curve> {
        let p = |x: f64, y: f64| Point3::new(x, y, z);
        vec![
            Curve::from(create_line_segment(p(5.0, -5.0), p(5.0, 0.0)).unwrap()),
            Curve::from(create_arc(p(0.0, 0.0), 5.0, 0.0, 180.0).unwrap()),
            Curve::from(create_line_segment(p(-5.0, 0.0), p(-5.0, -5.0)).unwrap()),
        ]
    };
    let curves: Vec<Curve> = section(0.0).into_iter().chain(section(10.0)).collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_skin_primitive(k, &[3, 3], &refs, 1, false)
        .unwrap()
        .brep
}

/// The edge of `b` through `p`.
fn edge_through(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
    let p = Point3::new(p[0], p[1], p[2]);
    brep_edges(b, None)
        .unwrap()
        .into_iter()
        .find(|&e| on_edge(k, b, e, p, 1e-9))
        .unwrap_or_else(|| panic!("no edge through {p:?}"))
}

fn counts(b: &Brep) -> [usize; 3] {
    [
        b.face_list().len(),
        b.edge_list().len(),
        b.vertex_list().len(),
    ]
}

fn planes(b: &Brep) -> usize {
    brep_faces(b, None)
        .unwrap()
        .into_iter()
        .filter(|&f| is_plane(b, f).unwrap())
        .count()
}

#[test]
fn the_legs_arch_is_two_planes_and_a_curved_top() {
    let mut k = Kernel::default();
    let b = legs_arch(&mut k);
    // three faces, two seams: 3 bottom, 3 top, 2 outer sides, 2 seams; 8 vertices
    assert_eq!(counts(&b), [3, 10, 8]);
    assert_eq!(planes(&b), 2);
    edge_through(&k, &b, [5.0, 0.0, 5.0]);
    edge_through(&k, &b, [-5.0, 0.0, 5.0]);
}

/// Extended 5 at its top from the arc's top edge or from a leg's, the whole top rises to
/// z = 15: the legs stay planes, each seam one edge, and the bottom stays.
#[test]
fn the_whole_top_rises_from_the_arc_or_a_leg() {
    for through in [[5.0 * W, 5.0 * W, 10.0], [5.0, -2.5, 10.0]] {
        let mut k = Kernel::default();
        let b = legs_arch(&mut k);
        let e = edge_through(&k, &b, through);
        let f = faces_of(&b, e).unwrap()[0];
        let out = extended_side(&mut k, &b, f, e, Continuity::Natural, 5.0)
            .unwrap_or_else(|err| panic!("{through:?}: {err:?}"))
            .unwrap_or_else(|| panic!("{through:?}: no extension"));
        let nb = &out.brep;
        assert_eq!(counts(nb), [3, 10, 8], "{through:?}");
        assert_eq!(planes(nb), 2, "{through:?}");
        // the vertices at the bottom or at the new top, none left at the old
        for &v in nb.vertex_list() {
            let z = nb.vertex(v).unwrap().point.z;
            assert!(
                z.abs() < 1e-6 || (z - 15.0).abs() < 1e-6,
                "{through:?}: z {z}"
            );
        }
        for p in [
            [5.0, 0.0, 12.5],
            [-5.0, 0.0, 12.5],
            [5.0, -2.5, 15.0],
            [5.0 * W, 5.0 * W, 15.0],
            [-5.0, -2.5, 15.0],
            [5.0, -2.5, 0.0],
        ] {
            edge_through(&k, nb, p);
        }
        // every face mapped; the old top of the arc is the new one
        assert_eq!(out.faces.len(), 3);
        let arc_top = edge_through(&k, &b, [5.0 * W, 5.0 * W, 10.0]);
        let new_top = edge_through(&k, nb, [5.0 * W, 5.0 * W, 15.0]);
        assert_eq!(
            out.edges
                .iter()
                .find(|(o, _)| *o == arc_top)
                .and_then(|(_, n)| *n),
            Some(new_top)
        );
    }
}

/// A leg's outer edge does not run on into the curved face: refused.
#[test]
fn a_legs_outer_edge_is_refused() {
    let mut k = Kernel::default();
    let b = legs_arch(&mut k);
    let e = edge_through(&k, &b, [5.0, -5.0, 5.0]);
    let f = faces_of(&b, e).unwrap()[0];
    assert!(matches!(
        extended_side(&mut k, &b, f, e, Continuity::Natural, 5.0),
        Err(SolidError::Unsupported { .. })
    ));
}
