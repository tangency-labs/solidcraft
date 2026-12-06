//! The tests of `topology::brep::p5` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::topology::brep::p5::create_wire_edge_from_curve;
use crate::topology::brep::p5::edge_curve;
use crate::topology::brep::p5::exact_bspline_of_edge;
use crate::topology::Brep;
use crate::topology::EdgeId;

/// A wire edge whose curve is the UV line from `uv0` to `uv1` on `surface`, and the
/// edge's interval.
fn curve_on_surface_edge(
    k: &mut Kernel,
    b: &mut Brep,
    surface: crate::surface::surface::Surface,
    uv0: Point3,
    uv1: Point3,
) -> (EdgeId, Extent1d) {
    use crate::curve::crv_on_surf::CrvOnSurf;
    use crate::curve::line::Line;
    let uv = Curve::from(Line::from_points(uv0, uv1, 2));
    let cos = Curve::from(CrvOnSurf::new(k, uv, surface, None, 2).expect("curve on surface"));
    let ivl = cos.natural_interval();
    let e = create_wire_edge_from_curve(k, b, cos, ivl).expect("wire edge");
    (e, ivl)
}

/// WR-598 on a screw sweep's wall: a B-spline net that keeps its definition beside it
/// but evaluates the net (`SurfaceKind::BSpline`), so the net's iso curve is the curve
/// on the wall exactly and is taken whatever the definition's bound: refusing it would
/// change nothing in space.
#[test]
fn wr598_iso_curve_on_a_sweep_wall_is_the_net_s() {
    let mut k = Kernel::default();
    let profile: Vec<Curve> = [(4.1, 0.0), (5.0, 0.0), (5.0, 0.9), (4.1, 0.9)]
        .iter()
        .zip([(5.0, 0.0), (5.0, 0.9), (4.1, 0.9), (4.1, 0.0)].iter())
        .map(|(&(ar, az), &(br, bz))| {
            Curve::from(crate::curve::line::Line::from_points(
                Point3::new(ar, 0.0, az),
                Point3::new(br, 0.0, bz),
                3,
            ))
        })
        .collect();
    let body = crate::sweep::screw::screw_sweep(
        &mut k,
        &profile,
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(0.0, 0.0, 1.0),
        1.0,
        1.0,
        1e-4,
    )
    .expect("screw sweep");
    let wall = crate::topology::brep::p1::faces(&body, None)
        .expect("faces")
        .into_iter()
        .find_map(|f| {
            let s = crate::topology::face::p2::surface(&body, f).ok()??;
            s.procedural_sweep().is_some().then(|| s.clone())
        })
        .expect("a wall that keeps its definition");
    let bound = wall.procedural_definition().expect("definition").bound();
    assert!(bound > 0.0, "{bound}");
    let dom = wall.natural_uv_domain_with_nurb(&k).expect("domain");
    let u = dom.u_interval().mid();
    let (v0, v1) = (dom.v_interval().min(), dom.v_interval().max());
    let mut b = Brep::new_with_infinite_region().expect("brep");
    let (e, ivl) = curve_on_surface_edge(
        &mut k,
        &mut b,
        wall,
        Point3::new(u, v0, 0.0),
        Point3::new(u, v1, 0.0),
    );
    let iso = exact_bspline_of_edge(&k, &b, e, ivl, bound / 2.0)
        .expect("answers")
        .expect("the net's iso curve");
    let cos = edge_curve(&b, e).expect("curve");
    let iso_ivl = iso.natural_interval();
    for s in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let p = iso
            .evaluate_point(&k, iso_ivl.evaluate(s))
            .expect("iso point");
        let q = cos.evaluate_point(&k, ivl.evaluate(s)).expect("edge point");
        assert!(p.closer_than(1e-9, q), "s {s}: {p:?} {q:?}");
    }
}
