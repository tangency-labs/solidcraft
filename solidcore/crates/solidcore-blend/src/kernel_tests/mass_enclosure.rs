//! The tests of `mass::enclosure` that build blends: they run above the blend layer.

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::knot;
use crate::blend::fillet_section::station::span;
use crate::blend::fillet_section::station::Nurbs;
use crate::kernel::Kernel;
use crate::mass::enclosure::*;
use crate::math::Point3;
use crate::topology::Brep;

/// The box 40 x 30 x 20 with its edge through (20, 30, 20) rounded at radius 3: the
/// round's face is rational and lies 20 to 40 from the origin.
fn rounded_box(k: &mut Kernel) -> Brep {
    let mut b = crate::primitive::api_primitives::create_box(
        k,
        Point3::new(0.0, 0.0, 0.0),
        40.0,
        30.0,
        20.0,
    )
    .unwrap();
    let q = Point3::new(20.0, 30.0, 20.0);
    let e = b
        .edge_list()
        .iter()
        .copied()
        .find(|&e| {
            crate::query::api_queries::edge_closest_point(k, &b, e, q)
                .is_ok_and(|c| c.closest.distance < 1e-9)
        })
        .unwrap();
    crate::blend::fillet_executive::api::fillet_edges(k, &mut b, &[e], 3.0, 1, 1, 1.0).unwrap();
    b
}

/// A cell of the round's face (a rational face 20 to 40 from the origin), a sixteenth of
/// its piece each way: the partials taken about the cell's middle ([`piece_partials`])
/// and about the origin ([`nurbs_partials_within_span`]) both hold the face's partials
/// at a grid of points of the cell (each point's own interval enclosure lies inside them,
/// so its exact partial does). Taken about the cell, each component of the first partial
/// along the direction the weights vary in is at least `NARROWER` times narrower (7.8 to
/// 17 times, measured). A box that is one point is enclosed exactly as before (no shift).
/// Taken about the origin, the quotient's `w_ij S` terms are as wide
/// as the face's distance from the origin: the area enclosure's cells then never proved
/// `|S_u x S_v|^2` positive, fell back to range times area, and spent the whole budget.
#[test]
fn a_far_rational_cells_partials_are_taken_about_the_cell() {
    use crate::blend::fillet_section::certificate::nurbs_partials_within_span;
    use crate::blend::fillet_section::station::nurbs_partials;
    const NARROWER: f64 = 6.0;
    let mut k = Kernel::default();
    let mut b = rounded_box(&mut k);
    let w = Work::new(&k, &mut b).unwrap();
    let weight = |cn: &Nurbs, i: usize, j: usize| cn.pw[4 * (i * cn.nv + j) + 3];
    // whether the weights vary along u (else along v), on a rational face
    let varies = |cn: &Nurbs| {
        let along_u = (0..cn.nv).any(|j| (1..cn.nu).any(|i| weight(cn, i, j) != weight(cn, 0, j)));
        let along_v = (0..cn.nu).any(|i| (1..cn.nv).any(|j| weight(cn, i, j) != weight(cn, i, 0)));
        (along_u || along_v).then_some(along_u)
    };
    let (cn, along_u) = w
        .faces
        .iter()
        .find_map(|f| varies(&f.cn).map(|d| (&f.cn, d)))
        .unwrap();
    let mid = |k: &[f64]| 0.5 * (k.first().unwrap() + k.last().unwrap());
    let (ku, kv) = (
        span(&cn.u, cn.p, cn.nu, mid(&cn.u)),
        span(&cn.v, cn.q, cn.nv, mid(&cn.v)),
    );
    // a sixteenth of the piece each way, about its middle
    let cell = |k: &[f64], s: usize| {
        let (a, b) = (knot(k, s as isize), knot(k, s as isize + 1));
        let (m, h) = (0.5 * (a + b), (b - a) / 32.0);
        (m - h, m + h)
    };
    let ((ua, ub), (va, vb)) = (cell(&cn.u, ku), cell(&cn.v, kv));
    let lk = 2;
    let new = piece_partials(cn, (ku, kv), Ivl::new(ua, ub), Ivl::new(va, vb), lk).unwrap();
    let old = nurbs_partials_within_span(cn, ku, kv, ua, ub, va, vb, lk).unwrap();
    let comps = |p: V3<Ivl>| [p.x, p.y, p.z];
    let inside = |p: Ivl, e: Ivl| e.lo <= p.lo && p.hi <= e.hi;
    // the grid's last point is the box's end exactly (a + (b - a) may round past b)
    let grid = |a: f64, b: f64, n: i32| {
        if n == 4 {
            b
        } else {
            a + (b - a) * f64::from(n) / 4.0
        }
    };
    for i in 0..=4 {
        for j in 0..=4 {
            let u = grid(ua, ub, i);
            let v = grid(va, vb, j);
            let at = nurbs_partials(cn, ku, kv, Ivl::from(u), Ivl::from(v), lk);
            for a in 0..=lk {
                for c in 0..=(lk - a) {
                    let x = comps(at.at(a, c));
                    for (name, e) in [("about the cell", &new), ("about the origin", &old)] {
                        for (xe, ee) in x.iter().zip(comps(e.at(a, c))) {
                            assert!(
                                inside(*xe, ee),
                                "{name}: P[{a}][{c}] at ({u}, {v}): {xe:?} not in {ee:?}"
                            );
                        }
                    }
                }
            }
        }
    }
    let width = |i: Ivl| i.hi - i.lo;
    let (a, c) = if along_u { (1, 0) } else { (0, 1) };
    for (n, o) in comps(new.at(a, c)).into_iter().zip(comps(old.at(a, c))) {
        assert!(
            NARROWER * width(n) <= width(o),
            "P[{a}][{c}]: {n:?} against {o:?}"
        );
    }
    // a box that is one point is enclosed as before, exactly
    let (u, v) = (0.5 * (ua + ub), 0.5 * (va + vb));
    assert_eq!(
        piece_partials(cn, (ku, kv), Ivl::from(u), Ivl::from(v), lk).unwrap(),
        nurbs_partials_within_span(cn, ku, kv, u, u, v, v, lk).unwrap()
    );
}

/// End-to-end volume, sign, and surface-area enclosures on `rounded_box` (which has a far
/// rational fillet face) stay sound and reach tight width; rational `SpanPoly` dispatch and
/// derivative accuracy are covered directly in `solidcore_kernel::mass::enclosure::tests`.
#[test]
fn rational_rounded_box_volume_and_area_enclosures() {
    let mut k = Kernel::default();
    let mut b = rounded_box(&mut k);
    let pi = std::f64::consts::PI;
    let exact_vol = 23_640.0 + 90.0 * pi;
    let exact_area = 4_942.0 + 64.5 * pi;

    let ev = enclose_volume(&k, &mut b, 1e-6 * exact_vol).unwrap();
    assert_eq!(ev.stop, EnclosureStop::Reached, "{ev:?}");
    assert!(ev.lo <= exact_vol && exact_vol <= ev.hi, "{ev:?}");

    match volume_sign(&k, &mut b).unwrap() {
        VolumeSign::Positive(v) => {
            assert!(v.lo <= exact_vol && exact_vol <= v.hi, "{v:?}");
        }
        other => panic!("expected Positive, got {other:?}"),
    }

    let ea = enclose_quantity(&k, &mut b, Quantity::Area, 1e-6 * exact_area).unwrap();
    assert_eq!(ea.stop, EnclosureStop::Reached, "{ea:?}");
    assert!(ea.lo <= exact_area && exact_area <= ea.hi, "{ea:?}");
}

/// #13644: the enclosure is of the volume the faces' definitions bound, not of their
/// nets'. `wr698`'s pipe root rounded r 2 (a traced round of one radius between NURBS
/// faces, the definition `definition_enclosable` takes) is built twice; in the second the
/// round's net has its middle control point moved `MOVE` along z, past the net's certified
/// bound but inside the face, so its trims, its edges and its definition stay as they were.
/// Both bodies bound the same volume, so each enclosure, asked `WIDTH` wide, holds it and
/// the two meet. Read on the nets they are apart by the volume the moved net sweeps, far
/// more than `WIDTH`.
#[test]
fn a_rounds_enclosure_holds_the_volume_its_definition_bounds_whatever_its_net() {
    use crate::blend::fillet_section::definition_box::definition_enclosable;
    use crate::math::Vec3;
    use crate::nurbs::b_spline_curve::ControlPointForm;
    use crate::nurbs::b_spline_surface::p1::SurfParamType;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::face;
    const MOVE: f64 = 1e-2;
    const WIDTH: f64 = 5e-4;
    let round = |b: &Brep| {
        b.faces()
            .ids()
            .find(|&f| {
                face::p2::surface(b, f)
                    .unwrap()
                    .is_some_and(definition_enclosable)
            })
            .expect("the round, a definition the enclosure reads")
    };
    let (k0, mut built) = super::blend_fillet_section_definition_box::wr698_rounded();
    let as_built = enclose_volume(&k0, &mut built, WIDTH).unwrap();
    let (k1, mut moved) = super::blend_fillet_section_definition_box::wr698_rounded();
    let f = round(&moved);
    let surface = moved.face_mut(f).unwrap().surface.as_mut().unwrap();
    let SurfaceKind::ProceduralBlend(d) = surface.kind_mut() else {
        panic!("the round is not a procedural blend");
    };
    let net = d.net_mut();
    let (i, j) = (
        net.number_control_points(SurfParamType::U) / 2,
        net.number_control_points(SurfParamType::V) / 2,
    );
    let (p, w) = net
        .control_point(ControlPointForm::EuclideanRational, i, j)
        .unwrap();
    net.set_control_point(
        ControlPointForm::EuclideanRational,
        i,
        j,
        p + Vec3::new(0.0, 0.0, MOVE),
        w,
    )
    .unwrap();
    let after = enclose_volume(&k1, &mut moved, WIDTH).unwrap();
    assert_eq!(as_built.stop, EnclosureStop::Reached, "{as_built:?}");
    assert_eq!(after.stop, EnclosureStop::Reached, "{after:?}");
    assert!(
        as_built.lo <= after.hi && after.lo <= as_built.hi,
        "the same definitions, enclosures apart: {as_built:?} and {after:?}"
    );
}

/// #13644's "Done when": a G² round's enclosure holds the volume its definition bounds. `wr698`'s
/// pipe root rounded r 2 with a section of contact order 2 and thumbweight 0.5 (a Gⁿ round of
/// one radius between NURBS faces, its section the rational form over the feet's jets) is
/// built twice; in the second the round's net has its middle control point moved `MOVE` along
/// z, far past the net's certified bound but inside the face, so its trims, its edges and its
/// definition stay as they were. Both bodies bound the same volume, so their enclosures,
/// asked `WIDTH` wide, meet. Each body is then enclosed again with the round replaced by its
/// net, a plain B-spline face: those two are apart by the volume the moved net sweeps, more
/// than either enclosure by the definition is wide, so their meeting is not their width. On
/// its definition the round's rails lie within its net's bound of its neighbours' edges, a
/// gap the boundary strips keep (the issue's strip term), so an enclosure may stop at that
/// floor before `WIDTH`.
#[test]
fn a_g2_rounds_enclosure_holds_the_volume_its_definition_bounds_whatever_its_net() {
    use crate::math::Vec3;
    use crate::nurbs::b_spline_curve::ControlPointForm;
    use crate::nurbs::b_spline_surface::p1::SurfParamType;
    use crate::surface::surface::{Surface, SurfaceKind};
    use crate::topology::face;
    const MOVE: f64 = 0.5;
    const WIDTH: f64 = 5e-4;
    let build = || super::blend_fillet_section_definition_box::wr698_rounded_with(2, 0.5);
    let round = |b: &Brep| {
        b.faces()
            .ids()
            .find(|&f| {
                face::p2::surface(b, f).unwrap().is_some_and(|s| {
                    matches!(s.kind(), SurfaceKind::ProceduralBlend(d)
                        if d.order() == 2 && d.law().is_none())
                })
            })
            .expect("the round, a G² section of one radius")
    };
    // the body enclosed as it is, then with its round replaced by the round's net
    let enclose = |k: &Kernel, b: &mut Brep| {
        let by_definition = enclose_volume(k, b, WIDTH).unwrap();
        let f = round(b);
        let surface = b.face_mut(f).unwrap().surface.as_mut().unwrap();
        let SurfaceKind::ProceduralBlend(d) = surface.kind() else {
            panic!("the round is not a procedural blend");
        };
        let net = d.net().copy();
        *surface = Surface::from(net);
        (by_definition, enclose_volume(k, b, WIDTH).unwrap())
    };
    let (k0, mut built) = build();
    let (as_built, net_built) = enclose(&k0, &mut built);
    let (k1, mut moved) = build();
    let f = round(&moved);
    let surface = moved.face_mut(f).unwrap().surface.as_mut().unwrap();
    let SurfaceKind::ProceduralBlend(d) = surface.kind_mut() else {
        panic!("the round is not a procedural blend");
    };
    let net = d.net_mut();
    let (i, j) = (
        net.number_control_points(SurfParamType::U) / 2,
        net.number_control_points(SurfParamType::V) / 2,
    );
    let (p, w) = net
        .control_point(ControlPointForm::EuclideanRational, i, j)
        .unwrap();
    net.set_control_point(
        ControlPointForm::EuclideanRational,
        i,
        j,
        p + Vec3::new(0.0, 0.0, MOVE),
        w,
    )
    .unwrap();
    let (after, net_after) = enclose(&k1, &mut moved);
    let ends = [EnclosureStop::Reached, EnclosureStop::Floor];
    for e in [&as_built, &after] {
        assert!(ends.contains(&e.stop), "{e:?}");
        assert_eq!(e.counts.on_net, 0, "{e:?}");
    }
    let gap = (net_after.lo - net_built.hi).max(net_built.lo - net_after.hi);
    assert!(
        as_built.hi - as_built.lo < gap && after.hi - after.lo < gap,
        "the nets {net_built:?} and {net_after:?} apart by less than the enclosures' widths: \
         {as_built:?} and {after:?}"
    );
    assert!(
        as_built.lo <= after.hi && after.lo <= as_built.hi,
        "the same definitions, enclosures apart: {as_built:?} and {after:?}"
    );
}

/// #13644: changing the net of a round with a linear radius law changes the volume on
/// the net. The enclosure on the definition still holds the same volume.
#[test]
fn a_linear_radius_round_is_enclosed_on_its_definition() {
    use crate::blend::fillet_executive::api::variable_radius_fillet;
    use crate::math::Vec3;
    use crate::nurbs::b_spline_curve::ControlPointForm;
    use crate::nurbs::b_spline_surface::p1::SurfParamType;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::brep::p1;
    use crate::topology::face;

    const LENGTH: f64 = 40.0;
    const R0: f64 = 1.0;
    const R1: f64 = 2.0;
    const WIDTH: f64 = 1e-3;
    let mut k = Kernel::default();
    let mut b = crate::primitive::api_primitives::create_box(
        &mut k,
        Point3::new(0.0, 0.0, 0.0),
        LENGTH,
        30.0,
        20.0,
    )
    .unwrap();
    let q = Point3::new(20.0, 30.0, 20.0);
    let edge = b
        .edge_list()
        .iter()
        .copied()
        .find(|&e| {
            crate::query::api_queries::edge_closest_point(&k, &b, e, q)
                .is_ok_and(|c| c.closest.distance < 1e-9)
        })
        .unwrap();
    variable_radius_fillet(&mut k, &mut b, &[edge], R0, R1, 1, 1).unwrap();
    assert_eq!(p1::faces(&b, None).unwrap().len(), 7);
    assert_eq!(p1::edges(&b, None).unwrap().len(), 15);
    assert_eq!(p1::vertices(&b, None).unwrap().len(), 10);
    // Both the solid region and the unbounded region have a shell on this boundary.
    assert_eq!(p1::shells(&mut k, &b, None).unwrap().len(), 2);
    let round = b
        .faces()
        .ids()
        .find(|&f| {
            face::p2::surface(&b, f).unwrap().is_some_and(|s| {
                matches!(s.kind(), SurfaceKind::ProceduralBlend(d)
                    if d.order() == 1 && d.law().is_some())
            })
        })
        .expect("the procedural round with a radius law");
    let original = enclose_volume(&k, &mut b, WIDTH).unwrap();
    let original_net = enclose_volume_on_nets(&k, &mut b, WIDTH).unwrap();

    let s = b.face_mut(round).unwrap().surface.as_mut().unwrap();
    let SurfaceKind::ProceduralBlend(d) = s.kind_mut() else {
        unreachable!();
    };
    let net = d.net_mut();
    let (nu, nv) = (
        net.number_control_points(SurfParamType::U),
        net.number_control_points(SurfParamType::V),
    );
    assert!(nu > 2 && nv > 2);
    let (i, j) = (nu / 2, nv / 2);
    let form = ControlPointForm::EuclideanRational;
    let (p, w) = net.control_point(form, i, j).unwrap();
    net.set_control_point(form, i, j, p + Vec3::new(0.0, 0.0, 0.5), w)
        .unwrap();
    let moved = enclose_volume(&k, &mut b, WIDTH).unwrap();
    let moved_net = enclose_volume_on_nets(&k, &mut b, WIDTH).unwrap();

    let gap = (moved_net.lo - original_net.hi).max(original_net.lo - moved_net.hi);
    assert!(
        original.hi - original.lo < gap && moved.hi - moved.lo < gap,
        "nets apart by {gap}: {original_net:?}, {moved_net:?}; defined: {original:?}, {moved:?}"
    );
    assert!(
        original.lo <= moved.hi && moved.lo <= original.hi,
        "the same definition, enclosures apart: {original:?} and {moved:?}"
    );
    // The balls' envelope is a cone. In a plane x = constant with inward distances
    // y and z, its ellipse satisfies (y-r)^2 + (z-r)^2 - r^2 =
    // k^2/(1+k^2) * (y+z-r)^2, where k is the radius slope and r = r(x).
    // The removed area is the triangle of legs r less the ellipse segment between
    // its tangencies. Integrate the resulting coefficient of r^2 along the edge.
    let slope = (R1 - R0) / LENGTH;
    let k2 = slope * slope;
    let half_angle = crate::math::det::acos(((1.0 + k2) / 2.0).sqrt());
    let unit_corner = (1.0 - ((1.0 + k2) / (1.0 - k2)).sqrt() * half_angle) / (1.0 - k2);
    let integral_r2 = LENGTH * (R0 * R0 + R0 * R1 + R1 * R1) / 3.0;
    let exact = LENGTH * 30.0 * 20.0 - unit_corner * integral_r2;
    for e in [original, moved] {
        assert!(
            e.lo <= exact && exact <= e.hi,
            "closed-form volume {exact}: {e:?}"
        );
        assert!(
            matches!(e.stop, EnclosureStop::Reached | EnclosureStop::Floor),
            "{e:?}"
        );
        assert_eq!(e.counts.on_net, 0, "{e:?}");
    }
}

/// #13644's "Done when": a G² round's enclosure holds the closed-form volume of the defined
/// round. The box `LENGTH` x 30 x 20 has its edge through (20, 30, 20) rounded at radius `R`
/// with a section of contact order 2 at the equal-area thumbweight, the default of a
/// curvature-continuous round. Between two planes the definition takes that thumbweight at
/// every station from the wedge, so that the section takes off the area the ball's circle
/// does, `r^2 (cot(alpha/2) - (pi - alpha)/2)` (`GnSectionFsg::equal_area_thumbweight`), at a
/// right angle `(1 - pi/4) r^2`. The ends are square to the edge, so the defined body's
/// volume is the box's less `(1 - pi/4) r^2` times the length, as
/// `issue_2972_volume_sign_enclosure.rs` takes it. (The definition's area integral is
/// Simpson's rule on 2 048 intervals of a smooth integrand, an error of the order of
/// `h^4`, about 6e-14 of the area, far below the enclosure's width.)
/// The round's net then has its middle control point moved half a unit along z, past its
/// certified bound but inside the face. Read on the nets, the two enclosures are apart.
/// Read on the definition, both hold the closed-form volume.
#[test]
fn an_equal_area_g2_rounds_enclosure_holds_the_closed_form_volume_whatever_its_net() {
    use crate::blend::fillet_executive::api::fillet_edges;
    use crate::blend::fillet_section::definition_box::section_enclosable;
    use crate::blend::fillet_section::section::GN_THUMBWEIGHT_EQUAL_AREA;
    use crate::math::Vec3;
    use crate::nurbs::b_spline_curve::ControlPointForm;
    use crate::nurbs::b_spline_surface::p1::SurfParamType;
    use crate::surface::surface::SurfaceKind;
    use crate::topology::brep::p1;
    use crate::topology::face;

    const LENGTH: f64 = 40.0;
    const R: f64 = 3.0;
    const WIDTH: f64 = 1e-3;
    let mut k = Kernel::default();
    let mut b = crate::primitive::api_primitives::create_box(
        &mut k,
        Point3::new(0.0, 0.0, 0.0),
        LENGTH,
        30.0,
        20.0,
    )
    .unwrap();
    let q = Point3::new(20.0, 30.0, 20.0);
    let edge = b
        .edge_list()
        .iter()
        .copied()
        .find(|&e| {
            crate::query::api_queries::edge_closest_point(&k, &b, e, q)
                .is_ok_and(|c| c.closest.distance < 1e-9)
        })
        .unwrap();
    fillet_edges(&mut k, &mut b, &[edge], R, 2, 2, GN_THUMBWEIGHT_EQUAL_AREA).unwrap();
    assert_eq!(p1::faces(&b, None).unwrap().len(), 7);
    assert_eq!(p1::edges(&b, None).unwrap().len(), 15);
    assert_eq!(p1::vertices(&b, None).unwrap().len(), 10);
    // Both the solid region and the unbounded region have a shell on this boundary.
    assert_eq!(p1::shells(&mut k, &b, None).unwrap().len(), 2);
    let round = b
        .faces()
        .ids()
        .find(|&f| {
            face::p2::surface(&b, f).unwrap().is_some_and(|s| {
                matches!(s.kind(), SurfaceKind::ProceduralBlend(d)
                    if d.order() == 2 && d.law().is_none())
            })
        })
        .expect("the round, a G² section at the equal-area thumbweight");
    assert!(
        face::p2::surface(&b, round)
            .unwrap()
            .is_some_and(section_enclosable),
        "the round is read on its definition"
    );
    let original = enclose_volume(&k, &mut b, WIDTH).unwrap();
    let original_net = enclose_volume_on_nets(&k, &mut b, WIDTH).unwrap();

    let s = b.face_mut(round).unwrap().surface.as_mut().unwrap();
    let SurfaceKind::ProceduralBlend(d) = s.kind_mut() else {
        unreachable!();
    };
    let net = d.net_mut();
    let (nu, nv) = (
        net.number_control_points(SurfParamType::U),
        net.number_control_points(SurfParamType::V),
    );
    assert!(nu > 2 && nv > 2);
    let (i, j) = (nu / 2, nv / 2);
    let form = ControlPointForm::EuclideanRational;
    let (p, w) = net.control_point(form, i, j).unwrap();
    net.set_control_point(form, i, j, p + Vec3::new(0.0, 0.0, 0.5), w)
        .unwrap();
    let moved = enclose_volume(&k, &mut b, WIDTH).unwrap();
    let moved_net = enclose_volume_on_nets(&k, &mut b, WIDTH).unwrap();

    let gap = (moved_net.lo - original_net.hi).max(original_net.lo - moved_net.hi);
    assert!(
        original.hi - original.lo < gap && moved.hi - moved.lo < gap,
        "nets apart by {gap}: {original_net:?}, {moved_net:?}; defined: {original:?}, {moved:?}"
    );
    let exact = LENGTH * 30.0 * 20.0 - (1.0 - std::f64::consts::FRAC_PI_4) * R * R * LENGTH;
    for e in [original, moved] {
        assert!(
            e.lo <= exact && exact <= e.hi,
            "closed-form volume {exact}: {e:?}"
        );
        assert!(
            matches!(e.stop, EnclosureStop::Reached | EnclosureStop::Floor),
            "{e:?}"
        );
        assert_eq!(e.counts.on_net, 0, "{e:?}");
    }
}

/// #31253's review: a round whose definition is not enclosed at a trim's end is read on its
/// net for the whole enclosure, as main reads every face, and counted; the body is not
/// refused. `wr698`'s pipe root rounded r 2 is read with every point's box on the round
/// refused (`refusing_point_reads`, since no body the tests build is refused there): its
/// enclosure is the one on the nets, bit for bit, with the round counted once. The sign reads
/// the nets first and decides there, so it is the same whether the round's definition would
/// be refused or not.
#[test]
fn a_round_whose_definition_is_not_enclosed_at_a_trims_end_is_read_on_its_net() {
    const WIDTH: f64 = 5e-4;
    let (k, mut b) = super::blend_fillet_section_definition_box::wr698_rounded();
    let on_nets = enclose_volume_on_nets(&k, &mut b, WIDTH).unwrap();
    let refused = refusing_point_reads(|| enclose_volume(&k, &mut b, WIDTH)).unwrap();
    assert_eq!(on_nets.counts.on_net, 0, "{on_nets:?}");
    assert_eq!(refused.counts.on_net, 1, "{refused:?}");
    assert_eq!(
        (refused.lo, refused.hi, refused.stop, refused.counts.cells),
        (on_nets.lo, on_nets.hi, on_nets.stop, on_nets.counts.cells),
        "read on its net: {refused:?} against {on_nets:?}"
    );
    let read = enclose_volume(&k, &mut b, WIDTH).unwrap();
    assert_eq!(read.counts.on_net, 0, "{read:?}");
    let sign = |s: VolumeSign| match s {
        VolumeSign::Positive(e) => e,
        other => panic!("expected Positive, got {other:?}"),
    };
    let as_main = sign(volume_sign(&k, &mut b).unwrap());
    let refusing = sign(refusing_point_reads(|| volume_sign(&k, &mut b)).unwrap());
    assert_eq!(refusing, as_main);
    assert_eq!(as_main.counts.on_net, 0, "{as_main:?}");
    assert!(
        as_main.lo <= on_nets.hi && on_nets.lo <= as_main.hi,
        "the sign's enclosure {as_main:?} meets the nets' {on_nets:?}"
    );
}
