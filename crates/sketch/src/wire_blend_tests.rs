use super::*;
use crate::{LinkKind, LinkSource};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn wire<'a>(sk: &'a Sketch, id: &str) -> &'a Wire {
    sk.wires.iter().find(|w| w.id == id).unwrap()
}

/// Where a curve ends and the direction it runs on in, which must be there.
fn leaving(sk: &Sketch, id: &str, end: WireEnd) -> (Vec3, Vec3) {
    wire(sk, id).end_leaving(end).unwrap()
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-9
}

/// The exact curve of a model edge from (20, 0, 30) to (0, 20, 30): a cubic that leaves its
/// start along +Y and arrives at its end along −X. `turned` keeps it the other way round, its
/// interval running from 1 down to 0.
fn bend(turned: bool) -> WireCurve {
    let piece = crate::wire::control_curve(&[v(20.0, 0.0, 30.0), v(20.0, 10.0, 30.0), v(10.0, 20.0, 30.0), v(0.0, 20.0, 30.0)], 3).unwrap();
    if turned { WireCurve { interval: [1.0, 0.0], ..piece } } else { piece }
}

/// The points [`bend`] is shown by: two coarse chords, neither along one of its end tangents.
fn bend_shown() -> [Vec3; 3] {
    [v(20.0, 0.0, 30.0), v(16.0, 16.0, 30.0), v(0.0, 20.0, 30.0)]
}

/// A 3D curve included from the model: its display points, and its exact curve.
fn included(sk: &mut Sketch, pts: &[Vec3], exact: Option<WireCurve>) -> String {
    let source = LinkSource::Edge { body: "Body1".into(), at: pts[0] };
    let link = sk.add_link_with_wires(LinkKind::Include, source, &[], &[pts.to_vec()]).unwrap();
    if let Some(piece) = exact {
        sk.set_link_wire_curves(&link, &[vec![piece]]).unwrap();
    }
    sk.wires.iter().find(|w| w.link.as_deref() == Some(link.as_str())).unwrap().id.clone()
}

/// A line along +X ending at (10, 0, 0) and a line along +Z starting at (20, 10, 5). The ends are
/// 15 mm apart (10² + 10² + 5² = 225), so each inner control point is 5 mm from its end: 5 mm on
/// along +X from the first, and 5 mm back along −Z from the second.
#[test]
fn a_blend_of_two_lines_is_the_cubic_a_third_of_the_span_along_each_tangent() {
    let mut sk = Sketch::new();
    let a = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let b = sk.add_drawn_wire_in(&[v(20.0, 10.0, 5.0), v(20.0, 10.0, 25.0)], WireSpace::Component).unwrap();
    let id = sk.blend_wire_ends((&a, WireEnd::End), (&b, WireEnd::Start)).unwrap();
    let blend = wire(&sk, &id);
    let want = [v(10.0, 0.0, 0.0), v(15.0, 0.0, 0.0), v(20.0, 10.0, 0.0), v(20.0, 10.0, 5.0)];
    assert_eq!(blend.fit.len(), 4, "{:?}", blend.fit);
    for (got, want) in blend.fit.iter().zip(want) {
        assert!(near(*got, want), "{got:?} vs {want:?}");
    }
    assert_eq!(blend.control.map(|c| c.degree), Some(3), "kept as a cubic control point spline");
    assert_eq!((blend.space, blend.link.is_none(), blend.arc.is_none()), (WireSpace::Component, true, true));
    // Its samples start and end on the two ends and set off along +X.
    assert!(near(blend.pts[0], want[0]) && near(*blend.pts.last().unwrap(), want[3]));
    let first = (blend.pts[1] - blend.pts[0]).normalized().unwrap();
    assert!(first.x > 0.99, "{first:?}");
    // Tangent at both joints: read backwards from each of its ends, the blend runs on against
    // the direction its reference runs on in.
    assert!(near(leaving(&sk, &id, WireEnd::Start).1, v(-1.0, 0.0, 0.0)));
    assert!(near(leaving(&sk, &id, WireEnd::End).1, v(0.0, 0.0, 1.0)));
    sk.validate_wires().unwrap();
}

/// The same two lines taken in the other order give the same curve, read backwards.
#[test]
fn the_blend_does_not_depend_on_which_end_is_picked_first() {
    let mut sk = Sketch::new();
    let a = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let b = sk.add_drawn_wire_in(&[v(20.0, 10.0, 5.0), v(20.0, 10.0, 25.0)], WireSpace::Component).unwrap();
    let forward = sk.blend_wire_ends((&a, WireEnd::End), (&b, WireEnd::Start)).unwrap();
    let backward = sk.blend_wire_ends((&b, WireEnd::Start), (&a, WireEnd::End)).unwrap();
    let (f, r) = (wire(&sk, &forward).fit.clone(), wire(&sk, &backward).fit.clone());
    assert!(f.iter().zip(r.iter().rev()).all(|(p, q)| near(*p, *q)), "{f:?} vs {r:?}");
}

/// An arc of radius 10 about the origin, counter-clockwise about +Z from (10, 0, 0) through
/// (0, 10, 0) to (−10, 0, 0): it arrives at its end heading −Y, and read backwards it leaves its
/// start heading −Y too.
#[test]
fn an_arc_runs_on_along_its_circles_tangent() {
    let mut sk = Sketch::new();
    let arc = sk.add_drawn_arc_in(&[v(10.0, 0.0, 0.0), v(0.0, 10.0, 0.0), v(-10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let (at, dir) = leaving(&sk, &arc, WireEnd::End);
    assert!(near(at, v(-10.0, 0.0, 0.0)) && near(dir, v(0.0, -1.0, 0.0)), "{at:?} {dir:?}");
    let (at, dir) = leaving(&sk, &arc, WireEnd::Start);
    assert!(near(at, v(10.0, 0.0, 0.0)) && near(dir, v(0.0, -1.0, 0.0)), "{at:?} {dir:?}");
}

/// A control point spline leaves each end along its control polygon's leg there; a fit point
/// spline leaves each end straight away from the next fit point (its mirrored end condition).
#[test]
fn splines_run_on_along_their_own_end_tangents() {
    let mut sk = Sketch::new();
    let control =
        sk.add_drawn_control_in(&[v(0.0, 0.0, 0.0), v(0.0, 0.0, 4.0), v(5.0, 0.0, 8.0), v(9.0, 0.0, 8.0)], 3, WireSpace::Component).unwrap();
    assert!(near(leaving(&sk, &control, WireEnd::Start).1, v(0.0, 0.0, -1.0)));
    assert!(near(leaving(&sk, &control, WireEnd::End).1, v(1.0, 0.0, 0.0)));
    let fit = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(3.0, 4.0, 0.0), v(10.0, 4.0, 6.0)], WireSpace::Component).unwrap();
    assert!(near(leaving(&sk, &fit, WireEnd::Start).1, v(-0.6, -0.8, 0.0)));
    let last = 85.0_f64.sqrt();
    assert!(near(leaving(&sk, &fit, WireEnd::End).1, v(7.0 / last, 0.0, 6.0 / last)));
}

/// A model edge's curve ([`bend`]), shown by two coarse chords. Its exact tangent at its end is
/// −X and at its start +Y; the chords point elsewhere, so the direction can only have come from
/// the exact curve.
#[test]
fn an_included_edge_gives_its_exact_tangent_not_its_display_chord() {
    let shown = bend_shown();
    let mut sk = Sketch::new();
    let edge = included(&mut sk, &shown, Some(bend(false)));
    let (at, dir) = leaving(&sk, &edge, WireEnd::End);
    assert!(near(at, v(0.0, 20.0, 30.0)) && near(dir, v(-1.0, 0.0, 0.0)), "{at:?} {dir:?}");
    let (at, dir) = leaving(&sk, &edge, WireEnd::Start);
    assert!(near(at, v(20.0, 0.0, 30.0)) && near(dir, v(0.0, -1.0, 0.0)), "{at:?} {dir:?}");
    // The same edge kept the other way round (its interval runs from 1 down to 0).
    let turned: Vec<Vec3> = shown.iter().rev().copied().collect();
    let edge = included(&mut sk, &turned, Some(bend(true)));
    assert!(near(leaving(&sk, &edge, WireEnd::Start).1, v(-1.0, 0.0, 0.0)));
    assert!(near(leaving(&sk, &edge, WireEnd::End).1, v(0.0, -1.0, 0.0)));
    // A curve known only as its points runs on along its last segment.
    let points_only = included(&mut sk, &[v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(1.0, 1.0, 0.0)], None);
    assert!(near(leaving(&sk, &points_only, WireEnd::End).1, v(0.0, 1.0, 0.0)));
    assert!(near(leaving(&sk, &points_only, WireEnd::Start).1, v(-1.0, 0.0, 0.0)));
}

/// A line ending at (0, 0, 0) heading −X, and the included edge above ending at
/// (0, 20, 30) heading −X: the ends are √(20² + 30²) = √1300 apart, and both inner control
/// points sit a third of that on along −X.
#[test]
fn a_blend_joins_a_drawn_line_to_an_included_edge() {
    let mut sk = Sketch::new();
    let line = sk.add_drawn_wire_in(&[v(10.0, 0.0, 0.0), v(0.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let edge = included(&mut sk, &bend_shown(), Some(bend(false)));
    let id = sk.blend_wire_ends((&line, WireEnd::End), (&edge, WireEnd::End)).unwrap();
    let reach = 1300.0_f64.sqrt() / 3.0;
    let want = [v(0.0, 0.0, 0.0), v(-reach, 0.0, 0.0), v(-reach, 20.0, 30.0), v(0.0, 20.0, 30.0)];
    let got = &wire(&sk, &id).fit;
    assert!(got.iter().zip(want).all(|(p, q)| near(*p, q)), "{got:?}");
}

#[test]
fn a_blend_is_refused_where_there_is_nothing_to_join() {
    let mut sk = Sketch::new();
    let a = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let b = sk.add_drawn_wire_in(&[v(10.0, 0.0, 0.0), v(10.0, 0.0, 10.0)], WireSpace::Component).unwrap();
    let point = sk.add_drawn_wire_in(&[v(5.0, 5.0, 5.0)], WireSpace::Component).unwrap();
    let world = sk.add_drawn_wire_in(&[v(50.0, 0.0, 0.0), v(60.0, 0.0, 0.0)], WireSpace::World).unwrap();
    let before = sk.clone();
    let refused = |sk: &mut Sketch, a: (&str, WireEnd), b: (&str, WireEnd)| sk.blend_wire_ends(a, b).unwrap_err().to_string();
    assert!(refused(&mut sk, (&a, WireEnd::End), (&b, WireEnd::Start)).contains("same place"));
    assert!(refused(&mut sk, (&a, WireEnd::End), (&a, WireEnd::End)).contains("same place"));
    assert!(refused(&mut sk, (&a, WireEnd::End), (&point, WireEnd::Start)).contains("is a 3D point"));
    assert!(refused(&mut sk, (&a, WireEnd::End), ("w99", WireEnd::Start)).contains("w99"));
    assert!(refused(&mut sk, (&a, WireEnd::End), (&world, WireEnd::Start)).contains("different coordinates"));
    assert_eq!(sk.wires, before.wires, "a refused blend leaves the sketch as it was");
    // The two ends of one curve can be joined: an open curve closed by its blend.
    let id = sk.blend_wire_ends((&b, WireEnd::End), (&a, WireEnd::Start)).unwrap();
    assert_eq!(wire(&sk, &id).fit.len(), 4);
}

/// The issue's line (0, 0, 0)–(10, 0, 0) and arc from A = (20, 5, 5) through (25, 10, 8) to
/// (30, 15, 5) (#34066).
fn line_and_arc(sk: &mut Sketch) -> (String, String) {
    let line = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let arc = sk.add_drawn_arc_in(&[v(20.0, 5.0, 5.0), v(25.0, 10.0, 8.0), v(30.0, 15.0, 5.0)], WireSpace::Component).unwrap();
    (line, arc)
}

/// The derivatives along its arc length of `curve` at `t`, read with its parameter (`rising`) or
/// against it, as far as `order`.
fn arc_length_jet(curve: &solidcraft_kernel::api::record::brep::Curve, t: f64, rising: bool, order: usize) -> Vec<Vec3> {
    let d: Vec<Vec3> = curves::curve_derivatives(curve, t, order, rising).unwrap().unwrap().into_iter().skip(1).collect();
    let mut e = cad_geom::hermite::unit_speed_derivatives(&d).unwrap();
    if !rising {
        for (i, x) in e.iter_mut().enumerate() {
            if i % 2 == 0 {
                *x = *x * -1.0;
            }
        }
    }
    e
}

/// The blend `id`'s derivatives along its length at its start and its end, each read the way it
/// runs.
fn blend_jets(sk: &Sketch, id: &str, order: usize) -> (Vec<Vec3>, Vec<Vec3>) {
    let c = wire(sk, id).control_curve().unwrap().curve;
    (arc_length_jet(&c, 0.0, true, order), arc_length_jet(&c, 1.0, true, order))
}

/// That the blend `id` from end `a` to end `b` meets each curve through `order` derivatives along
/// its arc length: from `a` it runs on the way `a` leaves its end, into `b` against the way `b`
/// leaves its end.
fn assert_meets(sk: &Sketch, id: &str, a: (&str, WireEnd), b: (&str, WireEnd), order: usize) {
    let (start, end) = blend_jets(sk, id, order);
    let jet_of = |(c, e): (&str, WireEnd), into: bool| {
        let (curve, t, rising) = wire(sk, c).end_piece(e).unwrap();
        arc_length_jet(&curve, t, rising != into, order)
    };
    for (k, (got, want)) in start.iter().zip(jet_of(a, false)).enumerate() {
        assert!(got.dist(want) < 1e-7 * (1.0 + want.len()), "{id} start, order {}: {got:?} vs {want:?}", k + 1);
    }
    for (k, (got, want)) in end.iter().zip(jet_of(b, true)).enumerate() {
        assert!(got.dist(want) < 1e-7 * (1.0 + want.len()), "{id} end, order {}: {got:?} vs {want:?}", k + 1);
    }
}

/// The issue's example at G2, G3 and G4. The arc's middle point lies 3 above the chord's midpoint
/// (25, 10, 5) from A to (30, 15, 5), a chord of half-length √50: its radius is
/// R = (50 + 3²)/(2·3) = 59/6 and its centre C = (25, 10, 5 − (R − 3)) = (25, 10, −11/6). Its
/// plane's normal is (B − A) × (end − A) = (5, 5, 3) × (10, 10, 0) ∝ (−1, 1, 0), so its tangent at
/// A is n × (A − C)/R = (41/6, 41/6, 10)/(√2·R). Along its length its curvature vector is
/// (C − A)/R², its rate −T/R² (no torsion, constant curvature), and the next −(C − A)/R⁴. The
/// line's are all zero past its tangent +X. The blend has 2k + 2 control points, degree 2k + 1.
#[test]
fn a_blend_meets_the_issues_line_and_arc_to_g4() {
    let mut sk = Sketch::new();
    let (line, arc) = line_and_arc(&mut sk);
    let r = 59.0 / 6.0;
    let (a, c) = (v(20.0, 5.0, 5.0), v(25.0, 10.0, -11.0 / 6.0));
    let t = v(41.0 / 6.0, 41.0 / 6.0, 10.0) * (1.0 / (2.0_f64.sqrt() * r));
    let kn = (c - a) * (1.0 / (r * r));
    let at_arc = [t, kn, t * (-1.0 / (r * r)), kn * (-1.0 / (r * r))];
    for order in 2..=4 {
        let id = sk.blend_wire_ends_to((&line, WireEnd::End), (&arc, WireEnd::Start), order).unwrap();
        let w = wire(&sk, &id);
        assert_eq!((w.fit.len(), w.control.map(|c| c.degree)), (2 * order + 2, Some(u8::try_from(2 * order + 1).unwrap())));
        assert_eq!(
            w.blend,
            Some(WireBlend { wire: id.clone(), a: line.clone(), a_end: WireEnd::End, b: arc.clone(), b_end: WireEnd::Start, order: order as u8 })
        );
        let (start, end) = blend_jets(&sk, &id, order);
        assert!(start[0].dist(v(1.0, 0.0, 0.0)) < 1e-9 && start.iter().skip(1).all(|e| e.len() < 1e-9), "G{order} start: {start:?}");
        for (k, (got, want)) in end.iter().zip(at_arc).enumerate() {
            assert!(got.dist(want) < 1e-9, "G{order} end, order {}: {got:?} vs {want:?}", k + 1);
        }
        // The curvature there is the arc's, 6/59.
        assert!((end[1].len() - 6.0 / 59.0).abs() < 1e-12);
        assert_meets(&sk, &id, (&line, WireEnd::End), (&arc, WireEnd::Start), order);
    }
    // G1 is main's cubic, a third of the chord along each tangent.
    let g1 = sk.blend_wire_ends_to((&line, WireEnd::End), (&arc, WireEnd::Start), 1).unwrap();
    let (control, _) = sk.blend_control_points((&line, WireEnd::End), (&arc, WireEnd::Start)).unwrap();
    assert_eq!(wire(&sk, &g1).fit, control.to_vec());
    for refused in [0, 5] {
        let e = sk.blend_wire_ends_to((&line, WireEnd::End), (&arc, WireEnd::Start), refused).unwrap_err().to_string();
        assert!(e.contains("G1 to G4"), "{e}");
    }
}

/// Every kind of curve end, read either way: a fit point spline's end cubic, a control point
/// spline's B-spline, an arc, and an included edge's exact curve kept either way round. Each
/// blend meets its curves to G3 at both joints.
#[test]
fn a_blend_meets_every_kind_of_curve_end_to_g3() {
    let mut sk = Sketch::new();
    let fit = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(3.0, 4.0, 0.0), v(10.0, 4.0, 6.0), v(12.0, -2.0, 9.0)], WireSpace::Component).unwrap();
    let control = sk
        .add_drawn_control_in(
            &[v(30.0, 0.0, 0.0), v(30.0, 0.0, 4.0), v(35.0, 3.0, 8.0), v(39.0, 0.0, 8.0), v(42.0, -5.0, 1.0)],
            3,
            WireSpace::Component,
        )
        .unwrap();
    let arc = sk.add_drawn_arc_in(&[v(-10.0, 0.0, 0.0), v(-10.0, 7.0, 7.0), v(-10.0, 14.0, 0.0)], WireSpace::Component).unwrap();
    let edge = included(&mut sk, &bend_shown(), Some(bend(false)));
    let turned: Vec<Vec3> = bend_shown().iter().rev().map(|p| *p + v(0.0, 0.0, 20.0)).collect();
    let mut flipped = bend(true);
    if let solidcraft_kernel::api::record::brep::Curve::Spline { points, .. } = &mut flipped.curve {
        for p in points.iter_mut() {
            p[2] += 20.0;
        }
    }
    let turned = included(&mut sk, &turned, Some(flipped));
    let ends = [WireEnd::Start, WireEnd::End];
    let curves = [&fit, &control, &arc, &edge, &turned];
    for (i, a) in curves.iter().enumerate() {
        for b in curves.iter().skip(i + 1) {
            for (ea, eb) in ends.iter().flat_map(|ea| ends.iter().map(move |eb| (*ea, *eb))) {
                let (a, b) = (a.as_str(), b.as_str());
                let id = sk.blend_wire_ends_to((a, ea), (b, eb), 3).unwrap();
                assert_meets(&sk, &id, (a, ea), (b, eb), 3);
            }
        }
    }
}

/// A blend follows its curves: moving the line's far end turns it, and moving the arc's
/// middle point bends the arc; after each the blend is the one made on the curves as they are,
/// and it still meets both to G2.
#[test]
fn a_blend_follows_its_curves_when_they_move_or_turn() {
    let mut sk = Sketch::new();
    let (line, arc) = line_and_arc(&mut sk);
    let id = sk.blend_wire_ends_to((&line, WireEnd::End), (&arc, WireEnd::Start), 2).unwrap();
    // The blend's ends are joined to the curves' ends; joints leave it to follow.
    let join = |sk: &mut Sketch, a: &str, ai: usize, b: &str, bi: usize| {
        sk.add_wire_constraint(WireConstraintKind::Coincident {
            a: crate::wire_solve::WirePoint { wire: a.into(), index: ai },
            b: crate::wire_solve::WirePoint { wire: b.into(), index: bi },
        })
        .unwrap()
    };
    join(&mut sk, &id, 0, &line, 1);
    join(&mut sk, &id, 5, &arc, 0);
    assert!(sk.is_following_blend(&id));
    sk.move_drawn_point(&line, 0, v(0.0, -4.0, 3.0)).unwrap();
    sk.solve_wires(None);
    let (want, _) = sk.blend_control_points_to((&line, WireEnd::End), (&arc, WireEnd::Start), 2).unwrap();
    assert_eq!(wire(&sk, &id).fit, want, "made again on the turned line");
    assert_meets(&sk, &id, (&line, WireEnd::End), (&arc, WireEnd::Start), 2);
    sk.move_drawn_point(&arc, 1, v(25.0, 12.0, 9.0)).unwrap();
    sk.solve_wires(None);
    let (want, _) = sk.blend_control_points_to((&line, WireEnd::End), (&arc, WireEnd::Start), 2).unwrap();
    assert_eq!(wire(&sk, &id).fit, want, "made again on the bent arc");
    assert_meets(&sk, &id, (&line, WireEnd::End), (&arc, WireEnd::Start), 2);
    // The line's end moves, and the blend's end with it (it was at the same place).
    sk.move_drawn_point(&line, 1, v(11.0, 1.0, 0.0)).unwrap();
    sk.solve_wires(None);
    assert_eq!(wire(&sk, &id).fit[0], v(11.0, 1.0, 0.0));
    assert_meets(&sk, &id, (&line, WireEnd::End), (&arc, WireEnd::Start), 2);
    // Saved and read back, it still knows what it follows.
    let json = serde_json::to_value(wire(&sk, &id)).unwrap();
    assert_eq!(json["blend"], serde_json::json!({"wire": id, "a": line, "a_end": "end", "b": arc, "b_end": "start", "order": 2}));
    let back: Wire = serde_json::from_value(json).unwrap();
    assert_eq!(&back, wire(&sk, &id));
}

/// A blend that does not know its curves (saved before it could) keeps its shape; so does one
/// whose inner control point a constraint holds, one whose end has been pulled off its curve's,
/// and one whose curve is gone (it forgets it).
#[test]
fn a_blend_keeps_its_shape_where_it_does_not_follow() {
    let mut sk = Sketch::new();
    let (line, arc) = line_and_arc(&mut sk);
    let old = sk.blend_wire_ends_to((&line, WireEnd::End), (&arc, WireEnd::Start), 2).unwrap();
    let held = sk.blend_wire_ends_to((&line, WireEnd::End), (&arc, WireEnd::Start), 2).unwrap();
    let pulled = sk.blend_wire_ends_to((&line, WireEnd::End), (&arc, WireEnd::Start), 2).unwrap();
    sk.wires.iter_mut().find(|w| w.id == old).unwrap().blend = None;
    let at = wire(&sk, &held).fit[2];
    sk.add_wire_constraint(WireConstraintKind::Fix { p: crate::wire_solve::WirePoint { wire: held.clone(), index: 2 }, at, exprs: None }).unwrap();
    assert_eq!(wire(&sk, &held).blend, None, "a constraint on an inner point takes the blend over for good");
    // `pulled`'s start leaves the line's end; it no longer sits on it.
    let mut fit = wire(&sk, &pulled).fit.clone();
    fit[0] = v(10.0, 0.0, 1.0);
    let pts = crate::wire::drawn_control(&fit, 5).unwrap();
    let w = sk.wires.iter_mut().find(|w| w.id == pulled).unwrap();
    (w.fit, w.pts) = (fit, pts);
    let before: Vec<Vec<Vec3>> = [&old, &held, &pulled].iter().map(|id| wire(&sk, id).fit.clone()).collect();
    assert!(![&old, &held, &pulled].iter().any(|id| sk.is_following_blend(id)));
    sk.move_drawn_point(&arc, 1, v(25.0, 12.0, 9.0)).unwrap();
    sk.solve_wires(None);
    let after: Vec<Vec<Vec3>> = [&old, &held, &pulled].iter().map(|id| wire(&sk, id).fit.clone()).collect();
    assert_eq!(after, before);
    // A blend on a curve that is deleted forgets it.
    let follows = sk.blend_wire_ends_to((&line, WireEnd::Start), (&arc, WireEnd::End), 3).unwrap();
    assert!(sk.is_following_blend(&follows));
    sk.remove_wires(std::slice::from_ref(&arc));
    assert_eq!(wire(&sk, &follows).blend, None);
}

/// Above G1 a curve known only as its points (projected onto a face, say) gives no curvature:
/// refused with the reason, the sketch as it was. G1 still joins it.
#[test]
fn a_blend_above_g1_needs_an_exact_curve() {
    let mut sk = Sketch::new();
    let line = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let points_only = included(&mut sk, &[v(20.0, 0.0, 0.0), v(21.0, 0.0, 0.0), v(21.0, 1.0, 0.0)], None);
    let before = sk.clone();
    let e = sk.blend_wire_ends_to((&line, WireEnd::End), (&points_only, WireEnd::Start), 2).unwrap_err().to_string();
    assert!(e.contains("known only as its points"), "{e}");
    assert_eq!(sk.wires, before.wires);
    sk.blend_wire_ends_to((&line, WireEnd::End), (&points_only, WireEnd::Start), 1).unwrap();
}

/// A G1 blend that follows its curves stays main's cubic as they move: the line from (0, 0, 0)
/// to (10, 0, 0) turned to start at (10, −10, 0) runs on past its end along +Y, so after the
/// move the inner control point next to it is a third of the chord on along +Y. A Fix on the
/// blend's end leaves it to follow. Breaking the line at (10, −5, 0) hands its end to the second
/// piece, and the blend follows that piece.
#[test]
fn a_g1_blend_follows_a_turned_line_and_a_broken_one() {
    let mut sk = Sketch::new();
    let (line, arc) = line_and_arc(&mut sk);
    let id = sk.blend_wire_ends_to((&line, WireEnd::End), (&arc, WireEnd::Start), 1).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix {
        p: crate::wire_solve::WirePoint { wire: id.clone(), index: 0 },
        at: v(10.0, 0.0, 0.0),
        exprs: None,
    })
    .unwrap();
    assert!(sk.is_following_blend(&id), "a Fix on its end leaves it to follow");
    sk.move_drawn_point(&line, 0, v(10.0, -10.0, 0.0)).unwrap();
    sk.solve_wires(None);
    // The chord from (10, 0, 0) to (20, 5, 5) is √150 long.
    let reach = 150.0_f64.sqrt() / 3.0;
    let fit = &wire(&sk, &id).fit;
    assert!(near(fit[1], v(10.0, reach, 0.0)), "{fit:?}");
    let pieces = sk.break_drawn_wire(&line, &[v(10.0, -5.0, 0.0)]).unwrap();
    assert_eq!(pieces.len(), 2);
    assert_eq!(wire(&sk, &id).blend.as_ref().map(|b| b.a.clone()), Some(pieces[1].clone()));
    assert!(sk.is_following_blend(&id));
    // The second piece turns: from (10, −5, 0) it now starts at (5, −5, 0), arriving along (1, 1, 0)/√2.
    sk.move_drawn_point(&pieces[1], 0, v(5.0, -5.0, 0.0)).unwrap();
    sk.solve_wires(None);
    let h = reach / 2.0_f64.sqrt();
    assert!(near(wire(&sk, &id).fit[1], v(10.0 + h, h, 0.0)), "{:?}", wire(&sk, &id).fit);
}

/// Lines along X over [−1, 0] and [3, 4] with a following G1 blend between them: its control
/// points are 0, 1, 2, 3 along X. Moving the first line's end to x = 1 moves the blend's end
/// with it, so for a moment its points are 1, 1, 2, 3, which make no curve; made again from the
/// lines they are 1, 5/3, 7/3, 3 (a third of the chord of 2 along each tangent), and the move
/// stands. The same when the 3D solve moves the end (a Fix at x = 1 on the joined ends). A
/// driven dimension to an inner control point only measures: the blend still follows, and the
/// dimension measures it where it follows to.
#[test]
fn a_blend_is_judged_after_it_follows_its_curves() {
    let make = |sk: &mut Sketch| {
        let a = sk.add_drawn_wire_in(&[v(-1.0, 0.0, 0.0), v(0.0, 0.0, 0.0)], WireSpace::Component).unwrap();
        let b = sk.add_drawn_wire_in(&[v(3.0, 0.0, 0.0), v(4.0, 0.0, 0.0)], WireSpace::Component).unwrap();
        let id = sk.blend_wire_ends_to((&a, WireEnd::End), (&b, WireEnd::Start), 1).unwrap();
        (a, id)
    };
    let want = [v(1.0, 0.0, 0.0), v(5.0 / 3.0, 0.0, 0.0), v(7.0 / 3.0, 0.0, 0.0), v(3.0, 0.0, 0.0)];
    let matches = |fit: &[Vec3]| fit.len() == 4 && fit.iter().zip(&want).all(|(g, w)| near(*g, *w));

    let mut sk = Sketch::new();
    let (a, id) = make(&mut sk);
    sk.move_drawn_point(&a, 1, v(1.0, 0.0, 0.0)).unwrap();
    assert!(matches(&wire(&sk, &id).fit), "{:?}", wire(&sk, &id).fit);

    let mut sk = Sketch::new();
    let (a, id) = make(&mut sk);
    let point = |wire: &str, index: usize| crate::wire_solve::WirePoint { wire: wire.into(), index };
    sk.add_wire_constraint(WireConstraintKind::Coincident { a: point(&a, 1), b: point(&id, 0) }).unwrap();
    sk.add_wire_dimension(WireConstraintKind::Distance { a: point(&id, 1), b: point(&id, 3), value: 2.0 }, None, true).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: point(&a, 1), at: v(1.0, 0.0, 0.0), exprs: None }).unwrap();
    assert!(sk.is_following_blend(&id), "a driven dimension leaves it to follow");
    let rep = sk.solve_wires(None);
    assert!(rep.ok && rep.blends_kept.is_empty(), "{rep:?}");
    assert!(matches(&wire(&sk, &id).fit), "{:?}", wire(&sk, &id).fit);
    assert!(sk.is_following_blend(&id));

    // The driven dimension measures the blend as it follows: with the first line's start fixed
    // at (−1, 1, 0) the line runs along (1, −1, 0)/√2 into (0, 0, 0), so the control point a
    // third of the chord of 3 on is (1/√2, −1/√2, 0), √(10 − 3√2) from (3, 0, 0).
    let mut sk = Sketch::new();
    let (a, id) = make(&mut sk);
    let driven = sk.add_wire_dimension(WireConstraintKind::Distance { a: point(&id, 1), b: point(&id, 3), value: 2.0 }, None, true).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: point(&a, 0), at: v(-1.0, 1.0, 0.0), exprs: None }).unwrap();
    assert!(sk.solve_wires(None).ok);
    let h = 0.5_f64.sqrt();
    assert!(near(wire(&sk, &id).fit[1], v(h, -h, 0.0)), "{:?}", wire(&sk, &id).fit);
    let value = sk.wire_constraints.iter().find(|c| c.id == driven).and_then(|c| c.kind.value()).unwrap();
    assert!((value - (10.0 - 3.0 * 2.0_f64.sqrt()).sqrt()).abs() < 1e-9, "{value}");
}

/// A blend record on a curve other than the blend it was made for (an older build that saved
/// the design put it back by its place in the list, say) is not followed: the curve keeps the
/// shape it was drawn with, and the blend itself, without its record, keeps its own.
#[test]
fn a_blend_record_on_another_curve_is_not_followed() {
    let mut sk = Sketch::new();
    let (line, arc) = line_and_arc(&mut sk);
    let id = sk.blend_wire_ends_to((&line, WireEnd::End), (&arc, WireEnd::Start), 2).unwrap();
    let blend = wire(&sk, &id).clone();
    let other = sk.add_drawn_control_in(&blend.fit, 5, WireSpace::Component).unwrap();
    let record = sk.wires.iter_mut().find(|w| w.id == id).unwrap().blend.take();
    sk.wires.iter_mut().find(|w| w.id == other).unwrap().blend = record;
    assert!(!sk.is_following_blend(&other) && !sk.is_following_blend(&id));
    let drawn = wire(&sk, &other).fit.clone();
    sk.move_drawn_point(&arc, 1, v(25.0, 10.0, 10.0)).unwrap();
    sk.solve_wires(None);
    assert_eq!(wire(&sk, &other).fit, drawn);
    assert_eq!(wire(&sk, &id).fit, blend.fit);
}
